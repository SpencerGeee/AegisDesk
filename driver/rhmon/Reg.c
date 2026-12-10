#include "RhMon.h"

/* REG_ENUMERATE_KEY_INFORMATION has no CompleteName field in the 26100 WDK;
   it carries the key Object. Resolve it with CmCallbackGetKeyObjectIDEx
   (the documented way to get a key object's path from a registry callback)
   and release the ID string afterwards. Falls back to ObQueryNameString if
   the ID lookup fails. */

static LARGE_INTEGER g_Cookie;
static BOOLEAN g_Registered;

static NTSTATUS RhmonRegCallback(PVOID ctx, PVOID cls, PVOID arg)
{
    UNREFERENCED_PARAMETER(ctx);
    if ((REG_NOTIFY_CLASS)(ULONG_PTR)cls != RegNtPreEnumerateKey) return STATUS_SUCCESS;
    {
        PREG_ENUMERATE_KEY_INFORMATION in = (PREG_ENUMERATE_KEY_INFORMATION)arg;
        UNICODE_STRING services = RTL_CONSTANT_STRING(L"\\Registry\\Machine\\System\\CurrentControlSet\\Services");
        PCUNICODE_STRING id = NULL;
        if (RhmonServiceIndex == MAXULONG || in->Index < RhmonServiceIndex) return STATUS_SUCCESS;
        if (!in->Object) return STATUS_SUCCESS;
        if (NT_SUCCESS(CmCallbackGetKeyObjectIDEx(&g_Cookie, in->Object, NULL, &id, 0)) && id) {
            if (RtlEqualUnicodeString(id, &services, TRUE)) in->Index++;
            CmCallbackReleaseKeyObjectIDEx(id);
            return STATUS_SUCCESS;
        }
        {
            UCHAR buf[512];
            POBJECT_NAME_INFORMATION name = (POBJECT_NAME_INFORMATION)buf;
            ULONG len = 0;
            if (NT_SUCCESS(ObQueryNameString(in->Object, name, sizeof(buf), &len)) &&
                RtlEqualUnicodeString(&name->Name, &services, TRUE))
                in->Index++;
        }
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
