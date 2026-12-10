#include "hud.h"

/* Fix vs. the sketch: the blend now weights the source by alpha
   (src*al/255 + dst*(255-al)/255); the sketch added the full source,
   overbrightening every composited pixel. */

static HANDLE g_map = NULL;
static PUCHAR g_base = NULL;
static HudMeta *g_meta = NULL;
static PUCHAR g_slots[2];
static LONG   g_slot = 0;

BOOLEAN Hud_Open(void)
{
    g_map = OpenFileMappingW(FILE_MAP_READ | FILE_MAP_WRITE, FALSE, L"Local\\AegisDesk.Capture.v3");
    if (!g_map) return FALSE;
    g_base = (PUCHAR)MapViewOfFile(g_map, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, 0);
    if (!g_base) { CloseHandle(g_map); g_map = NULL; return FALSE; }
    g_meta = (HudMeta *)g_base;
    g_slots[0] = g_base + 0x1000;
    g_slots[1] = g_slots[0] + (SIZE_T)HUD_SLOT_W * HUD_SLOT_H * 4;
    return TRUE;
}

void Hud_Close(void)
{
    if (g_base) { UnmapViewOfFile(g_base); g_base = NULL; }
    if (g_map) { CloseHandle(g_map); g_map = NULL; }
    g_meta = NULL;
}

BOOLEAN Hud_Meta(HudMeta *out) { if (!g_meta) return FALSE; *out = *g_meta; return TRUE; }

const HudFrame *Hud_Read(void)
{
    static HudFrame f;
    LONG seq, w, h, idx;
    if (!g_meta || !g_meta->enabled) return NULL;
    seq = g_meta->seq;
    if (seq & 1) return NULL;
    w = g_meta->w; h = g_meta->h;
    if (w <= 0 || h <= 0 || w > HUD_SLOT_W || h > HUD_SLOT_H) return NULL;
    idx = g_meta->frameSeq & 1;
    f.valid = TRUE; f.w = w; f.h = h; f.pitch = w * 4; f.px = g_slots[idx];
    if (g_meta->seq != seq) return NULL;
    return &f;
}

void Hud_BlendRect(PUCHAR dst, LONG dp, LONG w, LONG h, const HudFrame *f, LONG dx, LONG dy)
{
    LONG a = g_meta ? g_meta->opacity : 230;
    LONG hx = g_meta ? g_meta->x : 0, hy = g_meta ? g_meta->y : 0;
    for (LONG y = 0; y < h; y++) {
        LONG sy = dy + y - hy;
        if (sy < 0 || sy >= f->h) continue;
        PUCHAR s = f->px + (SIZE_T)sy * f->pitch;
        PUCHAR d = dst + (SIZE_T)y * dp;
        for (LONG x = 0; x < w; x++) {
            LONG sx = dx + x - hx;
            if (sx < 0 || sx >= f->w) continue;
            PUCHAR sp = s + (SIZE_T)sx * 4, dp4 = d + (SIZE_T)x * 4;
            LONG al = (LONG)sp[3] * a / 255;
            if (!al) continue;
            dp4[0] = (BYTE)(sp[0] * al / 255 + dp4[0] * (255 - al) / 255);
            dp4[1] = (BYTE)(sp[1] * al / 255 + dp4[1] * (255 - al) / 255);
            dp4[2] = (BYTE)(sp[2] * al / 255 + dp4[2] * (255 - al) / 255);
            dp4[3] = 255;
        }
    }
}

BOOLEAN Hud_DstRect(LONG texW, LONG texH, RECT *out)
{
    LONG ox = 0, oy = 0;
    HWND fg = GetForegroundWindow();
    RECT wr;
    if (!g_meta) return FALSE;

    if (!(texW == GetSystemMetrics(SM_CXVIRTUALSCREEN) && texH == GetSystemMetrics(SM_CYVIRTUALSCREEN))) {
        if (!fg || !GetWindowRect(fg, &wr) ||
            (wr.right - wr.left) != texW || (wr.bottom - wr.top) != texH) {
            if (!GetWindowRect(GetDesktopWindow(), &wr)) return FALSE;
            if ((wr.right - wr.left) != texW || (wr.bottom - wr.top) != texH) return FALSE;
            ox = wr.left; oy = wr.top;
        } else { ox = wr.left; oy = wr.top; }
    } else {
        ox = GetSystemMetrics(SM_XVIRTUALSCREEN);
        oy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    }

    out->left = g_meta->x - ox;
    out->top = g_meta->y - oy;
    out->right = out->left + g_meta->w;
    out->bottom = out->top + g_meta->h;
    if (out->left < 0) out->left = 0;
    if (out->top < 0) out->top = 0;
    if (out->right > texW) out->right = texW;
    if (out->bottom > texH) out->bottom = texH;
    return (out->right > out->left && out->bottom > out->top);
}
