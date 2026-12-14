#requires -Version 5.1
[CmdletBinding()]
param([string]$ExeName = 'RuntimeHost.exe', [switch]$Json, [string]$SavePatch)

Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public class W {
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr p);
  public delegate bool EnumProc(IntPtr h, IntPtr p);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetWindowDisplayAffinity(IntPtr h, out uint a);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", EntryPoint="GetWindowLongPtrW")] public static extern IntPtr GetWindowLongPtr(IntPtr h, int i);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern IntPtr MonitorFromWindow(IntPtr h, uint f);
  [DllImport("user32.dll")] public static extern bool GetMonitorInfoW(IntPtr m, ref MONITORINFO mi);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
  [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr ctx);
  [DllImport("kernel32.dll")] public static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
  [DllImport("advapi32.dll")] public static extern bool OpenProcessToken(IntPtr h, uint access, out IntPtr tok);
  [DllImport("advapi32.dll")] public static extern bool GetTokenInformation(IntPtr tok, int cls, out uint info, uint len, out uint retLen);
  [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr h);
  public static bool IsElevated(int pid) {
    IntPtr p = OpenProcess(0x1000, false, (uint)pid); // PROCESS_QUERY_LIMITED_INFORMATION
    if (p == IntPtr.Zero) return false;
    IntPtr tok; bool ok = OpenProcessToken(p, 8, out tok); // TOKEN_QUERY
    CloseHandle(p);
    if (!ok) return false;
    uint info; uint retLen;
    bool got = GetTokenInformation(tok, 20, out info, 4, out retLen); // TokenElevation
    CloseHandle(tok);
    return got && info != 0;
  }
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L,T,R,B; }
  [StructLayout(LayoutKind.Sequential)] public struct MONITORINFO { public int cb; public RECT m; public RECT w; public uint flags; }
  public static int Count() {
    var mon = new System.Collections.Generic.HashSet<IntPtr>();
    EnumWindows((h,p) => { mon.Add(MonitorFromWindow(h,2)); return true; }, IntPtr.Zero);
    return mon.Count;
  }
}
'@

# Per-monitor-v2 aware BEFORE any rect/metric query: otherwise GetWindowRect returns
# virtualized (scaled) coords while CopyFromScreen screenshots physical pixels, so
# -SavePatch captures the wrong region on scaled displays. All rects below are physical.
[void][W]::SetProcessDpiAwarenessContext([IntPtr](-4))

$procs = Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($ExeName)) -ErrorAction SilentlyContinue
if (-not $procs) { if ($Json) { '{"error":"process-not-running"}' }; exit 2 }
$pids = $procs.Id

$found = New-Object System.Collections.ArrayList
$cb = [W+EnumProc]{
  param($h,$p)
  $wpid = 0; [void][W]::GetWindowThreadProcessId($h,[ref]$wpid)
  if ($pids -contains [int]$wpid) {
    $a = 0; [void][W]::GetWindowDisplayAffinity($h,[ref]$a)
    $r = New-Object W+RECT; [void][W]::GetWindowRect($h,[ref]$r)
    $t = New-Object Text.StringBuilder 256; [void][W]::GetWindowTextW($h,$t,256)
    $ex = [W]::GetWindowLongPtr($h,-20).ToInt64()
    [void]$found.Add([pscustomobject]@{
      hwnd = [int64]$h; pid = $wpid; affinity = ('0x{0:X}' -f $a)
      affinityRaw = $a; visible = [W]::IsWindowVisible($h)
      exStyle = ('0x{0:X}' -f $ex); exStyleRaw = $ex
      title = $t.ToString()
      rect = @{ x = $r.L; y = $r.T; w = ($r.R - $r.L); h = ($r.B - $r.T) }
    })
  }
  return $true
}
[void][W]::EnumWindows($cb, [IntPtr]::Zero)

# The HUD is the excluded window. Prefer affinity==0x11 exactly: the loose
# exStyle heuristic also matches the (larger) workspace window.
$hud = $found | Where-Object { $_.affinityRaw -eq 0x11 } |
       Sort-Object { $_.rect.w * $_.rect.h } -Descending | Select-Object -First 1
# Fallback: affinity reads can transiently miss right after a hide/show toggle.
# Re-read affinity for decoy-titled tool windows (overlay titles rotate among these;
# the workspace is titled "<name> — Workspace" or untitled, never a decoy title).
$decoys = @('Settings','Zoom Meeting','Untitled - Notepad','Sound settings','Display settings','Bluetooth & devices','Mail')
if (-not $hud) {
  $cands = $found | Where-Object { $decoys -contains $_.title } | Sort-Object { $_.rect.w * $_.rect.h } -Descending
  foreach ($c in $cands) {
    $a2 = 0; [void][W]::GetWindowDisplayAffinity([IntPtr]$c.hwnd, [ref]$a2)
    if ($a2 -eq 0x11) { $c.affinityRaw = $a2; $c.affinity = '0x11'; $hud = $c; break }
  }
  if (-not $hud -and $cands) { $hud = $cands | Select-Object -First 1 }
}
if (-not $hud) { $hud = $found | Where-Object { $_.visible } |
       Sort-Object { $_.rect.w * $_.rect.h } -Descending | Select-Object -First 1 }
if (-not $hud) { $hud = $found | Sort-Object { $_.rect.w * $_.rect.h } -Descending | Select-Object -First 1 }

$fg = [W]::GetForegroundWindow()
$fgp = 0; [void][W]::GetWindowThreadProcessId($fg,[ref]$fgp)
$fgName = (Get-Process -Id $fgp -ErrorAction SilentlyContinue).ProcessName

$appPid = if ($hud) { $hud.pid } else { ($procs | Select-Object -First 1).Id }
$hookPath = Join-Path $PSScriptRoot '..\src-tauri\binaries\rh_capture.dll'
$out = [pscustomobject]@{
  hud           = $hud
  windows       = $found.Count
  monitors      = [W]::Count()
  # Virtual desktop (all monitors): SM_XVIRTUALSCREEN/Y/CX/CY = 76..79.
  # run.mjs maps the HUD rect into capture pixels against this — the
  # alternative (hud.rect + margin) is wrong on multi-monitor setups.
  desk          = @{ x = [W]::GetSystemMetrics(76); y = [W]::GetSystemMetrics(77); w = [W]::GetSystemMetrics(78); h = [W]::GetSystemMetrics(79) }
  # Primary monitor size in this (DPI-unaware) process's coordinate space.
  # getDisplayMedia auto-select captures the primary monitor, so run.mjs maps
  # the HUD rect against this, not the mixed-DPI virtual desktop above.
  primary       = @{ x = 0; y = 0; w = [W]::GetSystemMetrics(0); h = [W]::GetSystemMetrics(1) }
  scale         = if ($hud) { [W]::GetDpiForWindow([IntPtr]$hud.hwnd) / 96 } else { 1 }
  foreground    = $fgName
  # Caller elevation (this script's token) — kept for diagnostics.
  elevated      = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
  # App elevation (RuntimeHost token) — this is what APP_NOT_ELEVATED must judge,
  # otherwise a proctor launched from a normal shell false-trips forever.
  # Judge the HUD's owning pid, not an arbitrary RuntimeHost process: short-lived
  # `--canary` invocations are also RuntimeHost.exe and are not elevated.
  appElevated   = [W]::IsElevated($appPid)
  hookStaged    = Test-Path $hookPath
  processPath   = ($procs | Select-Object -First 1).Path
}

if ($SavePatch -and $hud) {
  $bmp = New-Object Drawing.Bitmap $hud.rect.w, $hud.rect.h
  $g = [Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($hud.rect.x, $hud.rect.y, 0, 0, $bmp.Size)
  $bmp.Save($SavePatch, [Drawing.Imaging.ImageFormat]::Png); $g.Dispose(); $bmp.Dispose()
}
if ($Json) { $out | ConvertTo-Json -Depth 5 -Compress } else { $out | Format-List }
