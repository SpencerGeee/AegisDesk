# Records every low-level key event to CSV. Run elevated-free.
param([string]$Out = "$PSScriptRoot\keys.csv", [int]$Seconds = 0)
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.Collections.Concurrent;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class KeyLog {
    delegate IntPtr Proc(int nCode, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] static extern IntPtr SetWindowsHookEx(int id, Proc p, IntPtr m, uint t);
    [DllImport("user32.dll")] static extern bool UnhookWindowsHookEx(IntPtr h);
    [DllImport("user32.dll")] static extern IntPtr CallNextHookEx(IntPtr h, int n, IntPtr w, IntPtr l);
    [DllImport("kernel32.dll")] static extern IntPtr GetModuleHandle(string n);

    [StructLayout(LayoutKind.Sequential)]
    struct KBDLL { public uint vk; public uint scan; public uint flags; public uint time; public IntPtr extra; }

    static Proc _proc;
    static IntPtr _hook;
    static StreamWriter _w;
    static readonly Stopwatch _sw = Stopwatch.StartNew();
    static readonly ConcurrentQueue<string> _q = new ConcurrentQueue<string>();
    static volatile bool _run = true;

    public static void Start(string path) {
        _w = new StreamWriter(path, false, new UTF8Encoding(false));
        _w.WriteLine("t_ms,vk,scan,flags,injected,down");
        _proc = Hook;
        _hook = SetWindowsHookEx(13, _proc, GetModuleHandle(null), 0);
        if (_hook == IntPtr.Zero) throw new Exception("hook failed");
        var t = new Thread(() => {
            while (_run || !_q.IsEmpty) {
                string line;
                while (_q.TryDequeue(out line)) _w.WriteLine(line);
                _w.Flush();
                Thread.Sleep(40);
            }
        }) { IsBackground = true };
        t.Start();
    }
    public static void Stop() {
        _run = false;
        Thread.Sleep(120);
        UnhookWindowsHookEx(_hook);
        _w.Flush(); _w.Close();
    }
    static IntPtr Hook(int n, IntPtr w, IntPtr l) {
        if (n >= 0) {
            var k = Marshal.PtrToStructure<KBDLL>(l);
            bool up = (k.flags & 0x80) != 0;
            bool inj = (k.flags & 0x10) != 0;
            _q.Enqueue(string.Format("{0:F3},{1},{2},{3},{4},{5}", _sw.Elapsed.TotalMilliseconds, k.vk, k.scan, k.flags, inj ? 1 : 0, up ? 0 : 1));
        }
        return CallNextHookEx(_hook, n, w, l);
    }
}
'@
[KeyLog]::Start($Out)
try {
    if ($Seconds -gt 0) { Start-Sleep -Seconds $Seconds }
    else { Write-Host "Recording. Press Ctrl+C when done." -ForegroundColor Yellow; while ($true) { Start-Sleep -Milliseconds 250 } }
}
finally { [KeyLog]::Stop(); Write-Host "Wrote $Out" -ForegroundColor Green }
