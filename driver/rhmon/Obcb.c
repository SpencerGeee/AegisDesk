#include "Hooks.h"

/* PROCESS_* access bits are UM winnt.h constants; current km headers only
   define PROCESS_ALL_ACCESS/PROCESS_DUP_HANDLE. Values per SDK winnt.h. */
#ifndef PROCESS_VM_READ
#define PROCESS_VM_READ        (0x0010)
#define PROCESS_VM_WRITE       (0x0020)
#define PROCESS_VM_OPERATION   (0x0008)
#define PROCESS_CREATE_THREAD  (0x0002)
#endif

static PVOID g_Reg;

static OB_PREOP_CALLBACK_STATUS PreOp(PVOID ctx, POB_PRE_OPERATION_INFORMATION info)
{
    UNREFERENCED_PARAMETER(ctx);
    if (info->KernelHandle) return OB_PREOP_SUCCESS;
    if (!g_State.HidePid) return OB_PREOP_SUCCESS;
    if (info->Operation != OB_OPERATION_HANDLE_CREATE) return OB_PREOP_SUCCESS;

    PEPROCESS target = (PEPROCESS)info->Object;
    if ((ULONG)(ULONG_PTR)PsGetProcessId(target) != (ULONG)g_State.HidePid) return OB_PREOP_SUCCESS;
    if ((ULONG)(ULONG_PTR)PsGetCurrentProcessId() == 4) return OB_PREOP_SUCCESS;

    info->Parameters->CreateHandleInformation.DesiredAccess &=
        ~(PROCESS_VM_READ | PROCESS_VM_WRITE | PROCESS_VM_OPERATION | PROCESS_CREATE_THREAD);
    return OB_PREOP_SUCCESS;
}

NTSTATUS RhObRegister(void)
{
    OB_OPERATION_REGISTRATION ops[1];
    OB_CALLBACK_REGISTRATION reg;

    RtlZeroMemory(ops, sizeof(ops));
    ops[0].ObjectType = PsProcessType;
    ops[0].Operations = OB_OPERATION_HANDLE_CREATE;
    ops[0].PreOperation = PreOp;

    RtlZeroMemory(&reg, sizeof(reg));
#if defined(OB_FLT_REGISTRATION_VERSION)
    reg.Version = OB_FLT_REGISTRATION_VERSION;
#elif defined(OB_CALLBACK_REGISTRATION_VERSION)
    reg.Version = OB_CALLBACK_REGISTRATION_VERSION;
#else
    reg.Version = 0x0100;
#endif
    reg.OperationRegistrationCount = 1;
    reg.OperationRegistration = ops;
    RtlInitUnicodeString(&reg.Altitude, L"321100");

    return ObRegisterCallbacks(&reg, &g_Reg);
}

VOID RhObUnregister(void)
{
    /* Export spelling in ntoskrnl/wdm.h is ObUnRegisterCallbacks (capital R). */
    if (g_Reg) { ObUnRegisterCallbacks(g_Reg); g_Reg = NULL; }
}
