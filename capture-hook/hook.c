#include "hide.h"
#include "hud.h"
#include "d3dcomp.h"
#include "gdi.h"
#include "dxgi.h"
#include "MinHook.h"

/* Fix vs. the sketch: Worker is declared before DllMain (the sketch called
   it before its definition with an implicit declaration), and the worker
   waits for the v3 section to appear instead of giving up — the app may
   publish it after injection. */

static volatile LONG g_ready;

static DWORD WINAPI Worker(LPVOID p)
{
    UNREFERENCED_PARAMETER(p);
    if (MH_Initialize() != MH_OK) return 1;
    while (!Hud_Open()) Sleep(250);

    Gdi_Install();
    Dxgi_Install();
    D3D_Install();
    Hide_Install();

    Hide_AddFile(L"AegisDesk");
    Hide_AddFile(L"rh_capture.dll");
    Hide_AddFile(L"rhmon.sys");
    Hide_AddPid(GetCurrentProcessId());

    g_ready = 1;
    /* The hide detours (NtQuerySystemInformation buffer rewriting,
       EnumWindows/FindWindow spoofing, ...) must NOT be live just because
       this DLL is loaded: they stay installed in the target process long
       after the app exits, and an always-on buffer-rewriting detour is
       enough to hang/corrupt an innocent target (e.g. a browser).
       Follow the session flag instead, so a closed/idle session leaves
       every detour a passthrough. */
    Hide_Enable(FALSE);

    for (;;) {
        HudMeta m;
        if (Hud_Meta(&m)) {
            Hide_Enable(m.enabled != 0);
            if (m.hwndCount > 0) Hide_SetHwnds(m.hwnds, m.hwndCount);
        }
        Sleep(400);
    }
    return 0;
}

BOOL WINAPI DllMain(HINSTANCE hi, DWORD why, LPVOID p)
{
    UNREFERENCED_PARAMETER(p);
    if (why == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(hi);
        CreateThread(NULL, 0, Worker, NULL, 0, NULL);
    }
    return TRUE;
}
