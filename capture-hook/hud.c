#include "hud.h"

/* Fixes vs. earlier sketch: magic/version validated on open; blend weights
   the source by alpha (the first sketch added full source, overbrightening);
   dst rect resolves the texture origin via monitor enumeration instead of
   guessing from the foreground window. */

static HANDLE g_map = NULL;
static PUCHAR g_base = NULL;
static HudMeta *g_meta = NULL;
static PUCHAR g_slots[2];

BOOLEAN Hud_Open(void)
{
    HudMeta probe;
    g_map = OpenFileMappingW(FILE_MAP_READ | FILE_MAP_WRITE, FALSE, L"Local\\AegisDesk.Capture.v3");
    if (!g_map) return FALSE;
    g_base = (PUCHAR)MapViewOfFile(g_map, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, 0);
    if (!g_base) { CloseHandle(g_map); g_map = NULL; return FALSE; }
    g_meta = (HudMeta *)g_base;
    probe = *g_meta;
    if ((ULONG)probe.magic != HUD_MAGIC || probe.version != HUD_VERSION) { Hud_Close(); return FALSE; }
    g_slots[0] = g_base + 0x1000;
    g_slots[1] = g_slots[0] + HUD_SLOT_SZ;
    return TRUE;
}

void Hud_Close(void)
{
    if (g_base) { UnmapViewOfFile(g_base); g_base = NULL; }
    if (g_map) { CloseHandle(g_map); g_map = NULL; }
    g_meta = NULL;
}

BOOLEAN Hud_Meta(HudMeta *out)
{
    if (!g_meta) return FALSE;
    *out = *g_meta;
    return TRUE;
}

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
    if (idx < 0 || idx > 1) return NULL;
    f.valid = TRUE; f.w = w; f.h = h; f.pitch = w * 4; f.px = g_slots[idx];
    if (g_meta->seq != seq) return NULL;
    return &f;
}

void Hud_BlendRect(PUCHAR dst, LONG dp, LONG w, LONG h, const HudFrame *f, LONG dx, LONG dy)
{
    LONG a = g_meta ? g_meta->opacity : 230;
    LONG hx = g_meta ? g_meta->x : 0, hy = g_meta ? g_meta->y : 0;
    if (a <= 0 || a > 255) a = 230;

    for (LONG y = 0; y < h; y++) {
        LONG sy = dy + y - hy;
        PUCHAR d = dst + (SIZE_T)y * dp;
        if (sy < 0 || sy >= f->h) continue;
        for (LONG x = 0; x < w; x++) {
            LONG sx = dx + x - hx;
            PUCHAR sp, dp4;
            LONG al;
            if (sx < 0 || sx >= f->w) continue;
            sp = f->px + (SIZE_T)sy * f->pitch + (SIZE_T)sx * 4;
            al = (LONG)sp[3] * a / 255;
            if (!al) continue;
            dp4 = d + (SIZE_T)x * 4;
            dp4[0] = (BYTE)(sp[0] * al / 255 + dp4[0] * (255 - al) / 255);
            dp4[1] = (BYTE)(sp[1] * al / 255 + dp4[1] * (255 - al) / 255);
            dp4[2] = (BYTE)(sp[2] * al / 255 + dp4[2] * (255 - al) / 255);
            dp4[3] = 255;
        }
    }
}

static BOOLEAN MatchMonitorOrigin(LONG texW, LONG texH, LONG *ox, LONG *oy)
{
    if (texW == GetSystemMetrics(SM_CXVIRTUALSCREEN) &&
        texH == GetSystemMetrics(SM_CYVIRTUALSCREEN)) {
        *ox = GetSystemMetrics(SM_XVIRTUALSCREEN);
        *oy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        return TRUE;
    }
    for (DWORD i = 0; i < 8; i++) {
        DISPLAY_DEVICEW dd; DEVMODEW dm;
        ZeroMemory(&dd, sizeof(dd)); ZeroMemory(&dm, sizeof(dm));
        dd.cb = sizeof(dd); dm.dmSize = sizeof(dm);
        if (!EnumDisplayDevicesW(NULL, i, &dd, 0)) break;
        if (!(dd.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP)) continue;
        if (!EnumDisplaySettingsExW(dd.DeviceName, ENUM_CURRENT_SETTINGS, &dm, 0)) continue;
        if ((LONG)dm.dmPelsWidth == texW && (LONG)dm.dmPelsHeight == texH) {
            *ox = dm.dmPosition.x; *oy = dm.dmPosition.y;
            return TRUE;
        }
    }
    return FALSE;
}

BOOLEAN Hud_DstRect(LONG texW, LONG texH, RECT *out)
{
    LONG ox = 0, oy = 0;
    RECT wr;

    if (!g_meta || !g_meta->enabled) return FALSE;

    if (!MatchMonitorOrigin(texW, texH, &ox, &oy)) {
        HWND fg = GetForegroundWindow();
        if (!fg || !GetWindowRect(fg, &wr)) return FALSE;
        if ((wr.right - wr.left) != texW || (wr.bottom - wr.top) != texH) return FALSE;
        ox = wr.left; oy = wr.top;
    }

    out->left   = g_meta->x - ox;
    out->top    = g_meta->y - oy;
    out->right  = out->left + g_meta->w;
    out->bottom = out->top + g_meta->h;
    if (out->left < 0) out->left = 0;
    if (out->top < 0) out->top = 0;
    if (out->right > texW) out->right = texW;
    if (out->bottom > texH) out->bottom = texH;
    return (out->right > out->left && out->bottom > out->top);
}
