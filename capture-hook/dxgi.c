#include "dxgi.h"
#include <dxgi1_2.h>
#include "MinHook.h"

/* Fixes vs. the sketch: vtable slots are named fields, not raw indices.
   The sketch's vt[9] for DuplicateOutput is GetDisplaySurfaceData-shaped
   (DuplicateOutput is slot 22; AcquireNextFrame is slot 8). */

typedef HRESULT (STDMETHODCALLTYPE *PFN_DUP)(IDXGIOutput1 *, IDXGIOutputDuplication **);
typedef HRESULT (STDMETHODCALLTYPE *PFN_ANF)(IDXGIOutputDuplication *, UINT, DXGI_OUTDUPL_FRAME_INFO *, IDXGIResource **);

static PFN_DUP realDUP; static PFN_ANF realANF;
static volatile LONG g_dup;

static void PaintFrame(IDXGIOutputDuplication *dup, IDXGIResource *res)
{
    ID3D11Texture2D *tex = NULL; ID3D11Texture2D *stage = NULL;
    ID3D11Device *dev = NULL; ID3D11DeviceContext *ctx = NULL;
    DXGI_OUTDUPL_DESC dd;
    D3D11_TEXTURE2D_DESC sd, td;
    D3D11_MAPPED_SUBRESOURCE m;
    const HudFrame *f = Hud_Read();
    RECT r;
    LONG w, h;

    if (!f || !res) return;
    if (FAILED(res->lpVtbl->QueryInterface(res, &IID_ID3D11Texture2D, (void **)&tex)) || !tex) return;
    tex->lpVtbl->GetDevice(tex, &dev);
    if (!dev) { tex->lpVtbl->Release(tex); return; }
    dev->lpVtbl->GetImmediateContext(dev, &ctx);
    if (!ctx) { dev->lpVtbl->Release(dev); tex->lpVtbl->Release(tex); return; }

    dup->lpVtbl->GetDesc(dup, &dd);
    if (!Hud_DstRect((LONG)dd.ModeDesc.Width, (LONG)dd.ModeDesc.Height, &r)) goto out;
    w = r.right - r.left; h = r.bottom - r.top;

    tex->lpVtbl->GetDesc(tex, &td);
    sd = td; sd.Width = (UINT)w; sd.Height = (UINT)h; sd.Usage = D3D11_USAGE_STAGING;
    sd.BindFlags = 0; sd.CPUAccessFlags = D3D11_CPU_ACCESS_READ | D3D11_CPU_ACCESS_WRITE;
    sd.MiscFlags = 0; sd.ArraySize = 1; sd.MipLevels = 1; sd.SampleDesc.Count = 1;
    if (FAILED(dev->lpVtbl->CreateTexture2D(dev, &sd, NULL, &stage)) || !stage) goto out;

    { D3D11_BOX b = { (UINT)r.left, (UINT)r.top, 0, (UINT)r.right, (UINT)r.bottom, 1 };
      ctx->lpVtbl->CopySubresourceRegion(ctx, (ID3D11Resource *)stage, 0, 0, 0, 0, (ID3D11Resource *)tex, 0, &b);
      if (SUCCEEDED(ctx->lpVtbl->Map(ctx, (ID3D11Resource *)stage, 0, D3D11_MAP_READ_WRITE, 0, &m))) {
          Hud_BlendRect((PUCHAR)m.pData, (LONG)m.RowPitch, w, h, f, r.left, r.top);
          ctx->lpVtbl->UpdateSubresource(ctx, (ID3D11Resource *)tex, 0, &b, m.pData, m.RowPitch, 0);
          ctx->lpVtbl->Unmap(ctx, (ID3D11Resource *)stage, 0);
      }
    }
out:
    if (stage) stage->lpVtbl->Release(stage);
    if (ctx) ctx->lpVtbl->Release(ctx);
    if (dev) dev->lpVtbl->Release(dev);
    if (tex) tex->lpVtbl->Release(tex);
}

static HRESULT STDMETHODCALLTYPE HookDUP(IDXGIOutput1 *o, IDXGIOutputDuplication **out)
{
    HRESULT hr = realDUP(o, out);
    if (SUCCEEDED(hr) && out && *out) InterlockedIncrement(&g_dup);
    return hr;
}
static HRESULT STDMETHODCALLTYPE HookANF(IDXGIOutputDuplication *d, UINT ms, DXGI_OUTDUPL_FRAME_INFO *info, IDXGIResource **res)
{
    HRESULT hr = realANF(d, ms, info, res);
    if (SUCCEEDED(hr) && res && *res && g_dup) PaintFrame(d, *res);
    return hr;
}

void Dxgi_Install(void)
{
    IDXGIFactory1 *fac = NULL; IDXGIAdapter1 *ad = NULL; IDXGIOutput *op = NULL; IDXGIOutput1 *o1 = NULL;
    void *dupFn, *anfFn;

    if (FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&fac)) || !fac) return;
    if (FAILED(fac->lpVtbl->EnumAdapters1(fac, 0, &ad)) || !ad) goto done;
    if (FAILED(ad->lpVtbl->EnumOutputs(ad, 0, &op)) || !op) goto done;
    if (FAILED(op->lpVtbl->QueryInterface(op, &IID_IDXGIOutput1, (void **)&o1)) || !o1) goto done;

    dupFn = (void *)o1->lpVtbl->DuplicateOutput;
    MH_CreateHook(dupFn, HookDUP, (void **)&realDUP);
    MH_EnableHook(dupFn);

    { IDXGIOutputDuplication *dup = NULL;
      if (realDUP && SUCCEEDED(realDUP(o1, &dup)) && dup) {
          anfFn = (void *)dup->lpVtbl->AcquireNextFrame;
          MH_CreateHook(anfFn, HookANF, (void **)&realANF);
          MH_EnableHook(anfFn);
          dup->lpVtbl->Release(dup);
      }
    }
done:
    if (o1) o1->lpVtbl->Release(o1);
    if (op) op->lpVtbl->Release(op);
    if (ad) ad->lpVtbl->Release(ad);
    if (fac) fac->lpVtbl->Release(fac);
}
