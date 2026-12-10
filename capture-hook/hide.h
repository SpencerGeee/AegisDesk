#pragma once
#include <windows.h>

void    Hide_Install(void);
void    Hide_Remove(void);
void    Hide_Enable(BOOLEAN on);
void    Hide_SetHwnds(const HWND *h, LONG n);
void    Hide_AddPid(ULONG pid);
void    Hide_AddFile(const WCHAR *name);
void    Hide_SetTitle(const WCHAR *title);
BOOLEAN Hide_IsHudHwnd(HWND h);
