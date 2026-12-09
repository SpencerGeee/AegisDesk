#include "Hooks.h"
/* No <winioctl.h>: in kernel mode CTL_CODE/FILE_DEVICE_UNKNOWN/METHOD_BUFFERED/
   FILE_ANY_ACCESS come from wdm.h; the UM header conflicts with it (macro
   redefinitions, DWORD) when both are visible. */

#define RH_DEVICE L"\\Device\\RhMon"
#define RH_LINK   L"\\DosDevices\\RhMon"

/* Function codes 0x800/0x801/0x802 — the Rust client (win32/kernel.rs) must
   use exactly 0x00222000 / 0x00222004 / 0x00222008. */
#define RH_IOCTL_SET_PID  CTL_CODE(FILE_DEVICE_UNKNOWN, 0x800, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define RH_IOCTL_CLEAR    CTL_CODE(FILE_DEVICE_UNKNOWN, 0x801, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define RH_IOCTL_STATUS   CTL_CODE(FILE_DEVICE_UNKNOWN, 0x802, METHOD_BUFFERED, FILE_ANY_ACCESS)

typedef struct _RH_STATUS {
    ULONG HooksInstalled;
    ULONG HidePid;
    ULONG HideDriverModule;
} RH_STATUS;

static NTSTATUS Dispatch(PDEVICE_OBJECT dev, PIRP irp)
{
    UNREFERENCED_PARAMETER(dev);
    PIO_STACK_LOCATION sp = IoGetCurrentIrpStackLocation(irp);
    NTSTATUS s = STATUS_SUCCESS;
    ULONG done = 0;

    switch (sp->MajorFunction) {
    case IRP_MJ_CREATE:
    case IRP_MJ_CLOSE:
        break;
    case IRP_MJ_DEVICE_CONTROL:
        if (sp->Parameters.DeviceIoControl.IoControlCode == RH_IOCTL_SET_PID) {
            if (sp->Parameters.DeviceIoControl.InputBufferLength >= sizeof(ULONG)) {
                InterlockedExchange(&g_State.HidePid, (LONG)*(ULONG*)irp->AssociatedIrp.SystemBuffer);
            } else s = STATUS_BUFFER_TOO_SMALL;
        } else if (sp->Parameters.DeviceIoControl.IoControlCode == RH_IOCTL_CLEAR) {
            InterlockedExchange(&g_State.HidePid, 0);
        } else if (sp->Parameters.DeviceIoControl.IoControlCode == RH_IOCTL_STATUS) {
            if (sp->Parameters.DeviceIoControl.OutputBufferLength >= sizeof(RH_STATUS)) {
                RH_STATUS* st = irp->AssociatedIrp.SystemBuffer;
                st->HooksInstalled = (ULONG)g_State.HooksInstalled;
                st->HidePid = (ULONG)g_State.HidePid;
                st->HideDriverModule = (ULONG)g_State.HideDriverModule;
                done = sizeof(RH_STATUS);
            } else s = STATUS_BUFFER_TOO_SMALL;
        } else s = STATUS_INVALID_DEVICE_REQUEST;
        break;
    default:
        s = STATUS_INVALID_DEVICE_REQUEST;
    }

    irp->IoStatus.Status = s;
    irp->IoStatus.Information = done;
    IoCompleteRequest(irp, IO_NO_INCREMENT);
    return s;
}

static VOID Unload(PDRIVER_OBJECT drv)
{
    RhRemoveHooks();
    RhObUnregister();
    UNICODE_STRING link;
    RtlInitUnicodeString(&link, RH_LINK);
    IoDeleteSymbolicLink(&link);
    if (drv->DeviceObject) IoDeleteDevice(drv->DeviceObject);
}

NTSTATUS DriverEntry(PDRIVER_OBJECT drv, PUNICODE_STRING reg)
{
    UNREFERENCED_PARAMETER(reg);
    RtlZeroMemory(&g_State, sizeof(g_State));
    g_State.HideDriverModule = 1;

    UNICODE_STRING dev, link;
    PDEVICE_OBJECT obj = NULL;
    RtlInitUnicodeString(&dev, RH_DEVICE);
    RtlInitUnicodeString(&link, RH_LINK);

    NTSTATUS s = IoCreateDevice(drv, 0, &dev, FILE_DEVICE_UNKNOWN, FILE_DEVICE_SECURE_OPEN, FALSE, &obj);
    if (!NT_SUCCESS(s)) return s;
    s = IoCreateSymbolicLink(&link, &dev);
    if (!NT_SUCCESS(s)) { IoDeleteDevice(obj); return s; }

    drv->MajorFunction[IRP_MJ_CREATE] = Dispatch;
    drv->MajorFunction[IRP_MJ_CLOSE] = Dispatch;
    drv->MajorFunction[IRP_MJ_DEVICE_CONTROL] = Dispatch;
    drv->DriverUnload = Unload;

    s = RhObRegister();
    if (!NT_SUCCESS(s)) { IoDeleteSymbolicLink(&link); IoDeleteDevice(obj); return s; }

    s = RhInstallHooks();
    if (!NT_SUCCESS(s)) {
        RhObUnregister();
        IoDeleteSymbolicLink(&link);
        IoDeleteDevice(obj);
        return s;
    }

    obj->Flags &= ~DO_DEVICE_INITIALIZING;
    return STATUS_SUCCESS;
}
