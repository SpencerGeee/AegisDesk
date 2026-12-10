#pragma once
#include <windows.h>

/* v3 page: magic/version validated on open (C hook refuses a stale/foreign
   section). Layout must match src/capture.rs `Meta` field-for-field. */

#define HUD_MAGIC   0x41475544u
#define HUD_VERSION 3
#define HUD_SLOT_W  3840
#define HUD_SLOT_H  2160
#define HUD_SLOT_SZ ((SIZE_T)HUD_SLOT_W * HUD_SLOT_H * 4)
#define HUD_HWND_MAX 16

typedef struct HudMeta {
    volatile LONG magic;
    volatile LONG version;
    volatile LONG seq;
    volatile LONG enabled;
    volatile LONG frameSeq;
    volatile LONG dirty;
    LONG  x, y, w, h;
    LONG  opacity;
    HWND  hwnds[HUD_HWND_MAX];
    LONG  hwndCount;
} HudMeta;

typedef struct HudFrame { BOOLEAN valid; LONG w, h; PUCHAR px; LONG pitch; } HudFrame;

BOOLEAN Hud_Open(void);
void    Hud_Close(void);
BOOLEAN Hud_Meta(HudMeta *out);
const HudFrame *Hud_Read(void);
void    Hud_BlendRect(PUCHAR dst, LONG dstPitch, LONG w, LONG h, const HudFrame *f, LONG dx, LONG dy);
BOOLEAN Hud_DstRect(LONG texW, LONG texH, RECT *out);
