#include "RhMon.h"

/* The sketch read in->CompleteName from a PRE_ENUMERATE struct that does not
   exist in the 26100 WDK. REG_ENUMERATE_KEY_INFORMATION carries the key
   Object instead; resolve its full path with ObQueryNameString and match
   the Services key that way. Stack-buffered: enumeration callbacks are
   frequent system-wide, so no pool allocation on this path. */

static LARGE_INTEGER g_Cookie;
static BOOLEAN g_Registered;

static NTSTATUS RhmonRegCallback(PVOID ctx, PVOID cls, PVOID arg)
{
    UNREFERENCED_PARAMETER(ctx);
    if ((REG_NOTIFY_CLASS)(ULONG_PTR)cls != RegNtPreEnumerateKey) return STATUS_SUCCESS;
    {
        PREG_ENUMERATE_KEY_INFORMATION in = (PREG_ENUMERATE_KEY_INFORMATION)arg;
        UNICODE_STRING services = RTL_CONSTANT_STRING(L"\\Registry\\Machine\\System\\CurrentControlSet\\Services");
        UCHAR buf[512];
        POBJECT_NAME_INFORMATION name = (POBJECT_NAME_INFORMATION)buf;
        ULONG len = 0;
        if (RhmonServiceIndex == MAXULONG || in->Index < RhmonServiceIndex) return STATUS_SUCCESS;
        if (!in->Object) return STATUS_SUCCESS;
        if (!NT_SUCCESS(ObQueryNameString(in->Object, name, sizeof(buf), &len))) return STATUS_SUCCESS;
        if (RtlEqualUnicodeString(&name->Name, &services, TRUE))
            in->Index++;
    }
    return STATUS_SUCCESS;
}

VOID RhmonFindServiceIndex(VOID)
{
    UNICODE_STRING path = RTL_CONSTANT_STRING(L"\\Registry\\Machine\\System\\CurrentControlSet\\Services");
    OBJECT_ATTRIBUTES oa;
    HANDLE h;
    ULONG i = 0;

    InitializeObjectAttributes(&oa, &path, OBJ_CASE_INSENSITIVE | OBJ_KERNEL_HANDLE, NULL, NULL);
    if (!NT_SUCCESS(ZwOpenKey(&h, KEY_ENUMERATE_SUB_KEYS, &oa))) return;

    for (;;) {
        UCHAR buf[512];
        PKEY_BASIC_INFORMATION kb = (PKEY_BASIC_INFORMATION)buf;
        ULONG len = 0;
        if (!NT_SUCCESS(ZwEnumerateKey(h, i, KeyBasicInformation, buf, sizeof(buf), &len))) break;
        {
            UNICODE_STRING nm;
            nm.Length = nm.MaximumLength = (USHORT)kb->NameLength;
            nm.Buffer = kb->Name;
            if (RtlEqualUnicodeString(&nm, &(UNICODE_STRING)RTL_CONSTANT_STRING(L"RhMon"), TRUE)) {
                RhmonServiceIndex = i;
                break;
            }
        }
        i++;
    }
    ZwClose(h);
}

NTSTATUS RhmonInitReg(VOID)
{
    UNICODE_STRING alt = RTL_CONSTANT_STRING(L"38700.1");
    NTSTATUS st;
    RhmonServiceIndex = MAXULONG;
    st = CmRegisterCallbackEx(RhmonRegCallback, &alt, g_DriverObj, NULL, &g_Cookie, NULL);
    if (NT_SUCCESS(st)) { g_Registered = TRUE; RhmonFindServiceIndex(); }
    return st;
}

VOID RhmonTeardownReg(VOID)
{
    if (g_Registered) { CmUnRegisterCallback(g_Cookie); g_Registered = FALSE; }
}
