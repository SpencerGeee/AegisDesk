#pragma once
#include <windows.h>

#define HUD_MAGIC 0x41475544u
#define HUD_SLOT_W 3840
#define HUD_SLOT_H 2160

typedef struct HudMeta {
    volatile LONG seq;
    volatile LONG enabled;
    volatile LONG frameSeq;
    volatile LONG dirty;
    LONG  x, y, w, h;
    LONG  opacity;
    HWND  hwnds[16];
    LONG  hwndCount;
} HudMeta;

typedef struct HudFrame { BOOLEAN valid; LONG w, h; PUCHAR px; LONG pitch; } HudFrame;

BOOLEAN Hud_Open(void);
void    Hud_Close(void);
const HudFrame *Hud_Read(void);
void    Hud_BlendRect(PUCHAR dst, LONG dstPitch, LONG w, LONG h, const HudFrame *f, LONG dx, LONG dy);
BOOLEAN Hud_DstRect(LONG texW, LONG texH, RECT *out);
BOOLEAN Hud_Meta(HudMeta *out);
