#pragma once
#include <ntifs.h>

typedef struct _RH_STATE {
    volatile LONG  HooksInstalled;
    volatile LONG  HidePid; /* PID fits in LONG for user processes */
    volatile LONG  HideDriverModule;
    PVOID          TrampQuerySystem;
    PVOID          TrampQueryDir;
    ULONG          LenQuerySystem; /* stolen length, needed to restore on detach */
    ULONG          LenQueryDir;
} RH_STATE, *PRH_STATE;

extern RH_STATE g_State;

NTSTATUS RhInstallHooks(void);
VOID     RhRemoveHooks(void);
NTSTATUS RhObRegister(void);
VOID     RhObUnregister(void);
ULONG    RhInstrLen(const UCHAR* code, ULONG max);
NTSTATUS RhHookAttach(PVOID target, PVOID detour, PVOID* trampoline, PULONG stolenLen);
VOID     RhHookDetach(PVOID target, PVOID trampoline, ULONG stolenLen);
