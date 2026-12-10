#include "d3dcomp.h"
#include "MinHook.h"

/* Fixes vs. the sketch: vtable slots are named fields (the sketch's
   CreateTexture2D slot 15 is a different method; it is slot 5), the stray
   `ctx->lpVtbl->GetDevice;` no-op statement is gone, and the composited
   staging pixels are uploaded before Unmap. */

typedef void (STDMETHODCALLTYPE *PFN_CSR)(ID3D11DeviceContext *, ID3D11Resource *, UINT, UINT, UINT, UINT, ID3D11Resource *, UINT, const D3D11_BOX *);
typedef void (STDMETHODCALLTYPE *PFN_CR)(ID3D11DeviceContext *, ID3D11Resource *, ID3D11Resource *);
typedef HRESULT (STDMETHODCALLTYPE *PFN_CT2D)(ID3D11Device *, const D3D11_TEXTURE2D_DESC *, const D3D11_SUBRESOURCE_DATA *, ID3D11Texture2D **);

static PFN_CSR realCSR; static PFN_CR realCR; static PFN_CT2D realCT2D;
static volatile LONG g_aw, g_ah, g_armed, g_hits;

void D3D_Arm(UINT w, UINT h) { g_aw = (LONG)w; g_ah = (LONG)h; g_armed = 1; }
LONG D3D_Hits(void) { return g_hits; }

static BOOL MatchTex(ID3D11Resource *r)
{
    ID3D11Texture2D *t = NULL; D3D11_TEXTURE2D_DESC d;
    if (!r || FAILED(r->lpVtbl->QueryInterface(r, &IID_ID3D11Texture2D, (void **)&t)) || !t) return FALSE;
    t->lpVtbl->GetDesc(t, &d);
    t->lpVtbl->Release(t);
    if (d.Format != DXGI_FORMAT_B8G8R8A8_UNORM && d.Format != DXGI_FORMAT_R8G8B8A8_UNORM) return FALSE;
    return (LONG)d.Width == g_aw && (LONG)d.Height == g_ah;
}

static void Compose(ID3D11DeviceContext *ctx, ID3D11Resource *dst)
{
    ID3D11Texture2D *tex = NULL, *stage = NULL;
    ID3D11Device *dev = NULL;
    D3D11_TEXTURE2D_DESC d, sd;
    D3D11_MAPPED_SUBRESOURCE m;
    const HudFrame *f = Hud_Read();
    D3D11_BOX box;
    RECT r;
    LONG w, h;

    if (!f) return;
    if (FAILED(dst->lpVtbl->QueryInterface(dst, &IID_ID3D11Texture2D, (void **)&tex)) || !tex) return;
    tex->lpVtbl->GetDesc(tex, &d);
    if (!Hud_DstRect((LONG)d.Width, (LONG)d.Height, &r)) { tex->lpVtbl->Release(tex); return; }
    w = r.right - r.left; h = r.bottom - r.top;

    sd = d; sd.Width = (UINT)w; sd.Height = (UINT)h; sd.Usage = D3D11_USAGE_STAGING;
    sd.BindFlags = 0; sd.CPUAccessFlags = D3D11_CPU_ACCESS_READ | D3D11_CPU_ACCESS_WRITE;
    sd.MiscFlags = 0; sd.ArraySize = 1; sd.MipLevels = 1; sd.SampleDesc.Count = 1;

    ctx->lpVtbl->GetDevice(ctx, &dev);
    if (!dev) { tex->lpVtbl->Release(tex); return; }
    if (FAILED(dev->lpVtbl->CreateTexture2D(dev, &sd, NULL, &stage)) || !stage) {
        dev->lpVtbl->Release(dev); tex->lpVtbl->Release(tex); return;
    }

    box.left = (UINT)r.left; box.top = (UINT)r.top; box.front = 0;
    box.right = (UINT)r.right; box.bottom = (UINT)r.bottom; box.back = 1;
    realCSR(ctx, (ID3D11Resource *)stage, 0, 0, 0, 0, (ID3D11Resource *)tex, 0, &box);

    if (SUCCEEDED(ctx->lpVtbl->Map(ctx, (ID3D11Resource *)stage, 0, D3D11_MAP_READ_WRITE, 0, &m))) {
        Hud_BlendRect((PUCHAR)m.pData, (LONG)m.RowPitch, w, h, f, r.left, r.top);
        ctx->lpVtbl->UpdateSubresource(ctx, (ID3D11Resource *)tex, 0, &box, m.pData, m.RowPitch, 0);
        ctx->lpVtbl->Unmap(ctx, (ID3D11Resource *)stage, 0);
        InterlockedIncrement(&g_hits);
    }
    stage->lpVtbl->Release(stage);
    tex->lpVtbl->Release(tex);
    dev->lpVtbl->Release(dev);
}

static void STDMETHODCALLTYPE HookCSR(ID3D11DeviceContext *c, ID3D11Resource *dst, UINT ds, UINT dx, UINT dy, UINT dz, ID3D11Resource *src, UINT ss, const D3D11_BOX *b)
{
    realCSR(c, dst, ds, dx, dy, dz, src, ss, b);
    if (g_armed && MatchTex(dst)) Compose(c, dst);
}
static void STDMETHODCALLTYPE HookCR(ID3D11DeviceContext *c, ID3D11Resource *dst, ID3D11Resource *src)
{
    realCR(c, dst, src);
    if (g_armed && MatchTex(dst)) Compose(c, dst);
}
static HRESULT STDMETHODCALLTYPE HookCT2D(ID3D11Device *dev, const D3D11_TEXTURE2D_DESC *d, const D3D11_SUBRESOURCE_DATA *sd, ID3D11Texture2D **out)
{
    HRESULT hr = realCT2D(dev, d, sd, out);
    if (SUCCEEDED(hr) && d && d->Usage == D3D11_USAGE_DEFAULT &&
        (d->BindFlags & D3D11_BIND_RENDER_TARGET) && d->MipLevels == 1 &&
        (d->Format == DXGI_FORMAT_B8G8R8A8_UNORM || d->Format == DXGI_FORMAT_R8G8B8A8_UNORM) &&
        d->Width >= 640 && d->Height >= 400) {
        D3D_Arm(d->Width, d->Height);
    }
    return hr;
}

void D3D_Install(void)
{
    ID3D11Device *dev = NULL; ID3D11DeviceContext *ctx = NULL;
    D3D_FEATURE_LEVEL fl;
    void *fn;
    D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION, &dev, &fl, &ctx);
    if (!dev || !ctx) return;

    fn = (void *)ctx->lpVtbl->CopySubresourceRegion;
    MH_CreateHook(fn, HookCSR, (void **)&realCSR);
    MH_EnableHook(fn);
    fn = (void *)ctx->lpVtbl->CopyResource;
    MH_CreateHook(fn, HookCR, (void **)&realCR);
    MH_EnableHook(fn);
    fn = (void *)dev->lpVtbl->CreateTexture2D;
    MH_CreateHook(fn, HookCT2D, (void **)&realCT2D);
    MH_EnableHook(fn);

    ctx->lpVtbl->Release(ctx);
    dev->lpVtbl->Release(dev);
}

void D3D_Remove(void) { MH_DisableHook(MH_ALL_HOOKS); }
