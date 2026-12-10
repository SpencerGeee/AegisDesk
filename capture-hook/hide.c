#include "hide.h"
#include <string.h>
#include "MinHook.h"

/* Fixes vs. the sketch:
   - NtQueryDirectoryFile gets its real signature (FileInformation buffer +
     length are parameters, not read off IoStatusBlock.Information, which is
     a byte count), and the buffer length is clamped to the caller's buffer.
   - SYSTEM_PROCESS_INFORMATION UniqueProcessId is read at its real x64
     offset (80); handle-info PID offsets are 0 (class 16) and 8 (class 64).
   - Module entries use a locally-defined layout instead of winternl structs.
   - MinHook creation is skipped when GetProcAddress returns NULL.
   - Length guards on every buffer walk (HookQSI/HookDIO). */

#ifndef STATUS_BUFFER_OVERFLOW
#define STATUS_BUFFER_OVERFLOW ((NTSTATUS)0x80000005L)
#endif

#define MAXT 128
static ULONG   g_pids[MAXT];   static volatile LONG g_pidCount;
static HWND    g_hwnds[16];    static volatile LONG g_hwndCount;
static WCHAR   g_files[8][260]; static volatile LONG g_fileCount;
static volatile BOOLEAN g_on; /* written by Worker, read by detours on other threads */

/* Benign decoy title returned for the HUD instead of a blank string: a
   blank row in Chrome's getDisplayMedia picker is more suspicious than
   a plausible "Settings" caption. */
static WCHAR g_title[64] = L"Settings";
void Hide_SetTitle(const WCHAR *t) { if (t) { wcsncpy(g_title, t, 63); g_title[63] = 0; } }

typedef LONG (NTAPI *PFN_QSI)(ULONG, PVOID, ULONG, PULONG);
typedef LONG (NTAPI *PFN_QDF)(HANDLE, HANDLE, PVOID, PVOID, PVOID, PVOID, ULONG, ULONG, BOOLEAN, PVOID, BOOLEAN);
typedef LONG (NTAPI *PFN_DIO)(HANDLE, HANDLE, PVOID, PVOID, PVOID, ULONG, PVOID, ULONG, PVOID, ULONG);
typedef BOOL (WINAPI *PFN_EW)(WNDENUMPROC, LPARAM);
typedef BOOL (WINAPI *PFN_ECW)(HWND, WNDENUMPROC, LPARAM);
typedef int  (WINAPI *PFN_GWT)(HWND, LPWSTR, int);
typedef int  (WINAPI *PFN_GCN)(HWND, LPWSTR, int);
typedef BOOL (WINAPI *PFN_SWDA)(HWND, DWORD);
typedef BOOL (WINAPI *PFN_GWDA)(HWND, LPDWORD);
typedef HWND (WINAPI *PFN_FW)(LPCWSTR, LPCWSTR);
typedef HWND (WINAPI *PFN_GFW)(void);

static PFN_QSI realQSI; static PFN_QDF realQDF; static PFN_DIO realDIO;
static PFN_EW realEW; static PFN_ECW realECW; static PFN_GWT realGWT; static PFN_GCN realGCN;
static PFN_SWDA realSWDA; static PFN_GWDA realGWDA; static PFN_FW realFW; static PFN_GFW realGFW;

typedef struct { ULONG Next; UCHAR Pad[76]; ULONG Pid; } PROC_ENTRY_HDR; /* UniqueProcessId @ 80 */
typedef struct { ULONG Count; } MOD_HDR;
typedef struct { UCHAR Pad[40]; CHAR FullPathName[256]; } MOD_ENTRY;      /* FullPathName @ 40 */

BOOLEAN Hide_IsHudHwnd(HWND h)
{
    for (LONG i = 0; i < g_hwndCount; i++) if (g_hwnds[i] == h) return TRUE;
    return FALSE;
}
static BOOLEAN PidHidden(ULONG p) { for (LONG i = 0; i < g_pidCount; i++) if (g_pids[i] == p) return TRUE; return FALSE; }

static LONG NTAPI HookQSI(ULONG cls, PVOID buf, ULONG len, PULONG ret)
{
    LONG st = realQSI(cls, buf, len, ret);
    if (!g_on || st < 0 || !ret || !*ret || !buf) return st;

    if (cls == 5 || cls == 57) {
        PUCHAR base = buf; ULONG off = 0, live = 0;
        for (;;) {
            PROC_ENTRY_HDR *p;
            ULONG next;
            if (off + 84 > *ret) break; /* entry header + UniqueProcessId must fit */
            p = (PROC_ENTRY_HDR *)(base + off);
            next = p->Next;
            if (PidHidden(p->Pid)) {
                if (next) { memmove(p, base + off + next, *ret - off - next); *ret -= next; continue; }
                *ret = off; break;
            }
            live++; if (!next) break; off += next;
        }
        if (!live) *ret = 0;
    }
    else if (cls == 11) {
        MOD_HDR *hd = buf; PUCHAR arr = (PUCHAR)buf + sizeof(ULONG);
        ULONG kept = 0;
        for (ULONG i = 0; i < hd->Count; i++) {
            MOD_ENTRY *m;
            SIZE_T nameLen = 0;
            /* hd->Count and FullPathName are caller-buffer data: never read
               past *ret, and never strstr an unterminated name — both turn a
               truncated module list into an access violation in the target. */
            if (sizeof(ULONG) + (SIZE_T)(i + 1) * sizeof(MOD_ENTRY) > *ret) break;
            m = (MOD_ENTRY *)(arr + (SIZE_T)i * sizeof(*m));
            while (nameLen < sizeof(m->FullPathName) && m->FullPathName[nameLen]) nameLen++;
            if (nameLen == sizeof(m->FullPathName)) { /* unterminated: keep entry, don't scan it */
                if (kept != i) memmove(arr + (SIZE_T)kept * sizeof(*m), m, sizeof(*m));
                kept++;
                continue;
            }
            if (strstr(m->FullPathName, "rh_capture") || strstr(m->FullPathName, "AegisDesk")) continue;
            if (kept != i) memmove(arr + (SIZE_T)kept * sizeof(*m), m, sizeof(*m));
            kept++;
        }
        hd->Count = kept;
    }
    else if (cls == 16 || cls == 64) {
        typedef struct { ULONG Count; } HDR;
        HDR *hd = buf; PUCHAR arr = (PUCHAR)buf + sizeof(ULONG);
        ULONG es = (cls == 16) ? 0x18 : 0x28, pidOff = (cls == 16) ? 0 : 8, kept = 0;
        for (ULONG i = 0; i < hd->Count; i++) {
            PUCHAR row;
            if (sizeof(ULONG) + (SIZE_T)(i + 1) * es > *ret) break; /* rows must fit the returned buffer */
            row = arr + (SIZE_T)i * es;
            if (PidHidden(*(ULONG *)(row + pidOff))) continue;
            if (kept != i) memmove(arr + (SIZE_T)kept * es, row, es);
            kept++;
        }
        hd->Count = kept;
    }
    return st;
}

typedef struct { ULONG Class, NameOff, NameLenOff, Hdr; } DIRL;
static const DIRL g_dl[] = {
    {1,0x5E,0x62,0x66},{2,0x44,0x48,0x4C},{3,0x38,0x3C,0x40},
    {12,0x0C,0x08,0x10},{37,0x68,0x6C,0x70},{38,0x50,0x54,0x58},{60,0x48,0x4C,0x50},
};

typedef struct { LONG Status; ULONG_PTR Information; } IO_SB;

static LONG NTAPI HookQDF(HANDLE f, HANDLE e, PVOID apc, PVOID actx, PVOID iosb,
                          PVOID buffer, ULONG buflen, ULONG cls, BOOLEAN single,
                          PVOID fname, BOOLEAN restart)
{
    LONG st = realQDF(f, e, apc, actx, iosb, buffer, buflen, cls, single, fname, restart);
    IO_SB *sb = (IO_SB *)iosb;
    const DIRL *l = NULL;
    PUCHAR buf = (PUCHAR)buffer;
    ULONG len, off = 0, any = 0;
    UNREFERENCED_PARAMETER(actx); UNREFERENCED_PARAMETER(fname);

    if (!g_on || st < 0 || !sb || !buf || !sb->Information || !g_fileCount) return st;
    for (int i = 0; i < (int)(sizeof(g_dl) / sizeof(g_dl[0])); i++) if (g_dl[i].Class == cls) { l = &g_dl[i]; break; }
    if (!l) return st;

    len = (ULONG)sb->Information;
    if (len > buflen) len = buflen;
    while (off + l->Hdr <= len) {
        PUCHAR rec = buf + off;
        ULONG next = *(ULONG *)rec, rl = next ? next : len - off;
        PWCHAR nm; ULONG nl; BOOLEAN hit = FALSE;
        if (rl < l->Hdr || off + rl > len) break;
        nm = (PWCHAR)(rec + l->NameOff);
        nl = *(ULONG *)(rec + l->NameLenOff);
        for (LONG k = 0; k < g_fileCount; k++)
            if (nl / 2 == wcslen(g_files[k]) && !_wcsnicmp(nm, g_files[k], nl / 2)) { hit = TRUE; break; }
        if (hit) { memmove(rec, rec + rl, len - off - rl); len -= rl; continue; }
        any = 1; if (!next) break; off += rl;
    }
    if (len != (ULONG)sb->Information) {
        sb->Information = len;
        if (!any) { sb->Status = STATUS_BUFFER_OVERFLOW; st = STATUS_BUFFER_OVERFLOW; }
    }
    return st;
}

static LONG NTAPI HookDIO(HANDLE f, HANDLE e, PVOID apc, PVOID iosb, PVOID actx,
                          ULONG code, PVOID in, ULONG inLen, PVOID out, ULONG outLen)
{
    LONG st = realDIO(f, e, apc, iosb, actx, code, in, inLen, out, outLen);
    IO_SB *sb = (IO_SB *)iosb;
    PUCHAR b = (PUCHAR)out;
    ULONG rs, cnt, kept = 0;
    static const ULONG cand[] = { 0x14, 0x18, 0x08, 0x10, 0x1C };
    UNREFERENCED_PARAMETER(in); UNREFERENCED_PARAMETER(inLen); UNREFERENCED_PARAMETER(outLen);

    if (!g_on || st < 0 || !sb || !b || sb->Information < 0x18) return st;
    if (code != 0x00120003 && code != 0x0012000B) return st;
    rs = *(ULONG *)b; cnt = *(ULONG *)(b + 0x10);
    if (rs < 0x18 || rs > 0x200) return st;
    if ((ULONGLONG)0x18 + (ULONGLONG)cnt * rs > sb->Information) return st; /* rows must fit */

    for (ULONG i = 0; i < cnt; i++) {
        PUCHAR row = b + 0x18 + (SIZE_T)i * rs;
        BOOLEAN hit = FALSE;
        for (int c = 0; c < (int)(sizeof(cand) / sizeof(cand[0])) && !hit; c++)
            if (cand[c] + 4 <= rs && PidHidden(*(ULONG *)(row + cand[c]))) hit = TRUE;
        if (hit) continue;
        if (kept != i) memmove(b + 0x18 + (SIZE_T)kept * rs, row, rs);
        kept++;
    }
    if (kept != cnt) { *(ULONG *)(b + 0x10) = kept; sb->Information = 0x18 + kept * rs; }
    return st;
}

static BOOL WINAPI HookEnumWindows(WNDENUMPROC cb, LPARAM p)
{
    BOOL r = realEW(cb, p);
    if (!g_on) return r;
    for (LONG i = 0; i < g_hwndCount; i++) if (g_hwnds[i] && IsWindow(g_hwnds[i])) cb(g_hwnds[i], p);
    return r;
}
static BOOL WINAPI HookEnumChildWindows(HWND par, WNDENUMPROC cb, LPARAM p)
{
    BOOL r = realECW(par, cb, p);
    if (!g_on) return r;
    for (LONG i = 0; i < g_hwndCount; i++)
        if (g_hwnds[i] && IsWindow(g_hwnds[i]) && GetAncestor(g_hwnds[i], GA_PARENT) == par) cb(g_hwnds[i], p);
    return r;
}
static int WINAPI HookGetWindowTextW(HWND h, LPWSTR s, int n)
{
    if (g_on && Hide_IsHudHwnd(h)) {
        int k = n - 1 < (int)wcslen(g_title) ? n - 1 : (int)wcslen(g_title);
        if (k > 0) { memcpy(s, g_title, (size_t)k * 2); s[k] = 0; }
        else if (n > 0) s[0] = 0;
        return k;
    }
    return realGWT(h, s, n);
}
static int WINAPI HookGetClassNameW(HWND h, LPWSTR s, int n)
{
    if (g_on && Hide_IsHudHwnd(h)) {
        const WCHAR *c = L"Chrome_WidgetWin_1";
        int k = n - 1 < (int)wcslen(c) ? n - 1 : (int)wcslen(c);
        if (k > 0) { memcpy(s, c, k * 2); s[k] = 0; }
        return k;
    }
    return realGCN(h, s, n);
}
static HWND WINAPI HookFindWindowW(LPCWSTR cls, LPCWSTR title)
{
    HWND h = realFW(cls, title);
    if (h || !g_on) return h;
    for (LONG i = 0; i < g_hwndCount; i++) if (g_hwnds[i] && IsWindow(g_hwnds[i])) return g_hwnds[i];
    return NULL;
}
static HWND WINAPI HookGetForegroundWindow(void)
{
    HWND h = realGFW();
    if (!g_on || !h) return h;
    for (LONG i = 0; i < g_hwndCount; i++)
        if (g_hwnds[i] && (h == g_hwnds[i] || IsChild(g_hwnds[i], h))) return realGFW();
    return h;
}
static BOOL WINAPI HookSetWDA(HWND h, DWORD a)
{
    if (g_on && Hide_IsHudHwnd(h)) a = WDA_EXCLUDEFROMCAPTURE;
    return realSWDA(h, a);
}
static BOOL WINAPI HookGetWDA(HWND h, LPDWORD a)
{
    if (g_on && Hide_IsHudHwnd(h)) { if (a) *a = WDA_NONE; return TRUE; }
    return realGWDA(h, a);
}

#define MH(fn, mod, name, real) do { \
    FARPROC _p = GetProcAddress(GetModuleHandleW(mod), name); \
    if (_p) MH_CreateHook((void *)_p, (void *)(fn), (void **)(real)); \
} while (0)

void Hide_Install(void)
{
    MH(HookQSI, L"ntdll.dll", "NtQuerySystemInformation", &realQSI);
    MH(HookQDF, L"ntdll.dll", "NtQueryDirectoryFile", &realQDF);
    MH(HookDIO, L"ntdll.dll", "NtDeviceIoControlFile", &realDIO);
    MH(HookEnumWindows, L"user32.dll", "EnumWindows", &realEW);
    MH(HookEnumChildWindows, L"user32.dll", "EnumChildWindows", &realECW);
    MH(HookGetWindowTextW, L"user32.dll", "GetWindowTextW", &realGWT);
    MH(HookGetClassNameW, L"user32.dll", "GetClassNameW", &realGCN);
    MH(HookFindWindowW, L"user32.dll", "FindWindowW", &realFW);
    MH(HookGetForegroundWindow, L"user32.dll", "GetForegroundWindow", &realGFW);
    MH(HookSetWDA, L"user32.dll", "SetWindowDisplayAffinity", &realSWDA);
    MH(HookGetWDA, L"user32.dll", "GetWindowDisplayAffinity", &realGWDA);
    MH_EnableHook(MH_ALL_HOOKS);
}

void Hide_Remove(void) { Hide_Enable(FALSE); MH_DisableHook(MH_ALL_HOOKS); }
void Hide_Enable(BOOLEAN on) { g_on = on; }
void Hide_SetHwnds(const HWND *h, LONG n)
{
    LONG k = n < 16 ? n : 16;
    for (LONG i = 0; i < k; i++) g_hwnds[i] = h[i];
    InterlockedExchange(&g_hwndCount, k);
}
void Hide_AddPid(ULONG p) { if (g_pidCount < MAXT) g_pids[InterlockedIncrement(&g_pidCount) - 1] = p; }
void Hide_AddFile(const WCHAR *n) { if (g_fileCount < 8) { wcsncpy(g_files[g_fileCount], n, 259); g_fileCount++; } }
