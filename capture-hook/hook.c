#include "hide.h"
#include "hud.h"
#include "d3dcomp.h"
#include "gdi.h"
#include "dxgi.h"
#include "MinHook.h"

/* Fix vs. the sketch: Worker is declared before DllMain (the sketch called
   it before its definition with an implicit declaration). */

static volatile LONG g_ready;

static DWORD WINAPI Worker(LPVOID p)
{
    UNREFERENCED_PARAMETER(p);
    if (MH_Initialize() != MH_OK) return 1;
    if (!Hud_Open()) return 1;

    Gdi_Install();
    Dxgi_Install();
    D3D_Install();
    Hide_Install();

    Hide_AddFile(L"AegisDesk");
    Hide_AddFile(L"rh_capture.dll");
    Hide_AddFile(L"rhmon.sys");

    g_ready = 1;
    Hide_Enable(TRUE);

    for (;;) {
        HudMeta m;
        if (Hud_Meta(&m) && m.hwndCount) Hide_SetHwnds(m.hwnds, m.hwndCount);
        Sleep(500);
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
