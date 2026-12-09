#include "Hooks.h"

RH_STATE g_State;

static VOID WriteAbsJmp(UCHAR* at, const VOID* dest)
{
    at[0] = 0xFF;
    at[1] = 0x25;
    *(ULONG*)(at + 2) = 0;
    *(ULONG_PTR*)(at + 6) = (ULONG_PTR)dest;
}

static NTSTATUS PatchCode(PVOID target, const UCHAR* patch, ULONG len)
{
    PMDL mdl = IoAllocateMdl(target, len, FALSE, FALSE, NULL);
    if (!mdl) return STATUS_INSUFFICIENT_RESOURCES;
    MmBuildMdlForNonPagedPool(mdl);
    PVOID mapped = MmMapLockedPagesSpecifyCache(mdl, KernelMode, MmCached, NULL, FALSE,
                                                NormalPagePriority | MdlMappingNoExecute);
    if (!mapped) { IoFreeMdl(mdl); return STATUS_INSUFFICIENT_RESOURCES; }
    RtlCopyMemory(mapped, patch, len);
    MmUnmapLockedPages(mapped, mdl);
    IoFreeMdl(mdl);
    return STATUS_SUCCESS;
}

NTSTATUS RhHookAttach(PVOID target, PVOID detour, PVOID* trampoline, PULONG stolenLen)
{
    ULONG total = 0;
    while (total < 14) {
        ULONG l = RhInstrLen((UCHAR*)target + total, 32);
        if (l == 0 || total + l > 32) return STATUS_NOT_SUPPORTED;
        total += l;
    }

    /* ExAllocatePoolWithTag(NonPagedPoolNx): ExAllocatePool2 needs a newer
       NTDDI than we compile against, and the classic API is always present. */
    UCHAR* tramp = (UCHAR*)ExAllocatePoolWithTag(NonPagedPoolNx, total + 14, 'nohR');
    if (!tramp) return STATUS_INSUFFICIENT_RESOURCES;

    RtlCopyMemory(tramp, target, total);
    WriteAbsJmp(tramp + total, (UCHAR*)target + total);

    UCHAR patch[32] = {0};
    WriteAbsJmp(patch, detour);
    RtlFillMemory(patch + 14, total - 14, 0x90);

    NTSTATUS s = PatchCode(target, patch, total);
    if (!NT_SUCCESS(s)) { ExFreePoolWithTag(tramp, 'nohR'); return s; }

    *trampoline = tramp;
    if (stolenLen) *stolenLen = total;
    return STATUS_SUCCESS;
}

VOID RhHookDetach(PVOID target, PVOID trampoline, ULONG stolenLen)
{
    if (!trampoline) return;
    /* Restore the full stolen length, not just 14 bytes: bytes past the jmp
       were NOP-filled and may belong to an instruction straddling offset 14. */
    PatchCode(target, (UCHAR*)trampoline, stolenLen ? stolenLen : 14);
    ExFreePoolWithTag(trampoline, 'nohR');
}
