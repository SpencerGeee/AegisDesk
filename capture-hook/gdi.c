#include "gdi.h"
#include "MinHook.h"

typedef BOOL (WINAPI *PFN_BB)(HDC, int, int, int, int, HDC, int, int, DWORD);
typedef BOOL (WINAPI *PFN_SB)(HDC, int, int, int, int, HDC, int, int, int, int, DWORD);
typedef BOOL (WINAPI *PFN_PW)(HWND, HDC, UINT);

static PFN_BB realBB; static PFN_SB realSB; static PFN_PW realPW;

static void Paint(HDC dc)
{
    const HudFrame *f = Hud_Read();
    RECT r;
    if (!f) return;
    if (!GetClipBox(dc, &r) || r.right <= r.left) return;
    if (!Hud_DstRect(r.right - r.left, r.bottom - r.top, &r)) return;
    {
        LONG x = r.left, y = r.top;
        BITMAPINFO bi = { 0 };
        bi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        bi.bmiHeader.biWidth = f->w;
        bi.bmiHeader.biHeight = -f->h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;
        SetDIBitsToDevice(dc, x, y, f->w, f->h, 0, 0, 0, f->h,
                          f->px, &bi, DIB_RGB_COLORS);
    }
}

static BOOL WINAPI HookBitBlt(HDC d, int dx, int dy, int w, int h, HDC s, int sx, int sy, DWORD rop)
{
    BOOL r = realBB(d, dx, dy, w, h, s, sx, sy, rop);
    if (r) Paint(d);
    return r;
}
static BOOL WINAPI HookStretchBlt(HDC d, int dx, int dy, int w, int h, HDC s, int sx, int sy, int sw, int sh, DWORD rop)
{
    BOOL r = realSB(d, dx, dy, w, h, s, sx, sy, sw, sh, rop);
    if (r) Paint(d);
    return r;
}
static BOOL WINAPI HookPrintWindow(HWND h, HDC dc, UINT fl)
{
    BOOL r = realPW(h, dc, fl);
    if (r) Paint(dc);
    return r;
}

void Gdi_Install(void)
{
    HMODULE g = GetModuleHandleW(L"gdi32.dll"), u = GetModuleHandleW(L"user32.dll");
    FARPROC p;
    if ((p = GetProcAddress(g, "BitBlt")) != NULL) {
        MH_CreateHook((void *)p, HookBitBlt, (void **)&realBB);
        MH_EnableHook((void *)p);
    }
    if ((p = GetProcAddress(g, "StretchBlt")) != NULL) {
        MH_CreateHook((void *)p, HookStretchBlt, (void **)&realSB);
        MH_EnableHook((void *)p);
    }
    if ((p = GetProcAddress(u, "PrintWindow")) != NULL) {
        MH_CreateHook((void *)p, HookPrintWindow, (void **)&realPW);
        MH_EnableHook((void *)p);
    }
}
