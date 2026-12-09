#include "Hooks.h"

static ULONG ModRmLen(const UCHAR* p, ULONG avail)
{
    if (avail < 1) return 0;
    UCHAR modrm = p[0];
    ULONG len = 1;
    UCHAR mod = (UCHAR)(modrm >> 6), rm = (UCHAR)(modrm & 7);
    if (mod != 3 && rm == 4) {
        if (avail < 2) return 0;
        UCHAR sib = p[1];
        len++;
        if (mod == 0 && (sib & 7) == 5) len += 4;
    }
    if (mod == 0 && rm == 5) len += 4;
    else if (mod == 1) len += 1;
    else if (mod == 2) len += 4;
    return len <= avail ? len : 0;
}

/* Intentionally tiny length decoder covering the instruction shapes that
   actually appear in NtQuerySystemInformation/NtQueryDirectoryObject
   prologues (hotpatch, `mov r10,rcx`, `mov eax,<ssn>`, `sub rsp,imm8`,
   `mov [rsp+..],reg`-adjacent forms). Unknown opcodes return 0, which
   fails the attach rather than guessing a boundary. */
ULONG RhInstrLen(const UCHAR* code, ULONG max)
{
    ULONG i = 0;
    BOOLEAN rexw = FALSE;

    while (i < max) {
        UCHAR b = code[i];
        if (b == 0x66 || b == 0x67 || b == 0xF2 || b == 0xF3 ||
            b == 0x2E || b == 0x3E || b == 0x26 || b == 0x36 || b == 0x64 || b == 0x65) { i++; continue; }
        break;
    }
    if (i < max && code[i] >= 0x40 && code[i] <= 0x4F) { rexw = (code[i] & 0x08) != 0; i++; }
    if (i >= max) return 0;

    UCHAR op = code[i++];
    ULONG m;

    if (op >= 0x50 && op <= 0x57) return i;              /* push reg */
    if (op >= 0x58 && op <= 0x5F) return i;              /* pop reg */
    if (op == 0x90 || op == 0xCC || op == 0xC3) return i;
    if (op == 0xEB) return (i + 1 <= max) ? i + 1 : 0;   /* jmp rel8 */
    if (op == 0xE8 || op == 0xE9) return (i + 4 <= max) ? i + 4 : 0; /* call/jmp rel32 */
    if (op == 0x0F) {
        if (i >= max) return 0;
        if (code[i] == 0x05) return (i + 1 <= max) ? i + 1 : 0; /* syscall */
        if (code[i] == 0x1F) {                                  /* nop ModRM */
            m = ModRmLen(code + i + 1, max - (i + 1));
            return (m && i + 1 + m <= max) ? i + 1 + m : 0;
        }
        return 0;
    }
    if (op == 0x83) { m = ModRmLen(code + i, max - i); return (m && i + m + 1 <= max) ? i + m + 1 : 0; }
    if (op == 0x81) { m = ModRmLen(code + i, max - i); return (m && i + m + 4 <= max) ? i + m + 4 : 0; }
    if (op == 0xC7) { m = ModRmLen(code + i, max - i); return (m && i + m + 4 <= max) ? i + m + 4 : 0; }
    if (op >= 0xB8 && op <= 0xBF) { ULONG n = rexw ? 8 : 4; return (i + n <= max) ? i + n : 0; }
    if (op >= 0xB0 && op <= 0xB7) return (i + 1 <= max) ? i + 1 : 0; /* mov r8,imm8 */
    if (op == 0x89 || op == 0x8B || op == 0x8D || op == 0x39 || op == 0x3B ||
        op == 0x85 || op == 0x31 || op == 0x33 || op == 0x03 || op == 0x2B || op == 0x63 ||
        op == 0x88 || op == 0x8A || op == 0x3A || op == 0x38) {
        m = ModRmLen(code + i, max - i); return (m && i + m <= max) ? i + m : 0;
    }
    if (op == 0xFF) {
        m = ModRmLen(code + i, max - i);
        if (!m) return 0;
        /* /2 call, /4 jmp indirect have no immediate tail in ModRM form here */
        return (i + m <= max) ? i + m : 0;
    }
    return 0;
}
