#requires -Version 5.1
param(
  [string[]]$Check = @('Windows','Process','Modules','Objects','Tcp','Driver','Hidden','State','Dirs','Services','Affinity','EnumWindows','Rwx','Mz'),
  [Alias('Pid')][int]$ProcessId = 0,
  [Alias('AppPid')][int]$AppPid = 0,
  [int]$HudHwnd = 0,
  [string]$Ns = 'rh'
)
if ($AppPid -ne 0) { $ProcessId = $AppPid }
. (Join-Path $PSScriptRoot 'audit-lib.ps1')
$ErrorActionPreference = 'Stop'

Add-Type @'
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class W {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll")] public static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool GetWindowDisplayAffinity(IntPtr h, out uint a);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  public static List<string> Scan() {
    var found = new List<string>();
    EnumWindows((h, l) => {
      var t = new StringBuilder(512); GetWindowTextW(h, t, 512);
      var c = new StringBuilder(256); GetClassNameW(h, c, 256);
      uint a; GetWindowDisplayAffinity(h, out a);
      uint p; GetWindowThreadProcessId(h, out p);
      if (a == 0x11) found.Add(String.Format("EXCLUDED pid={0} title='{1}' class='{2}'", p, t, c));
      return true;
    }, IntPtr.Zero);
    return found;
  }
}
'@

Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class D {
  [StructLayout(LayoutKind.Sequential)] public struct US { public ushort L, M; public IntPtr B; }
  [StructLayout(LayoutKind.Sequential)] public struct OA { public uint L; public IntPtr R; public US N; public uint A; public IntPtr S; }
  [StructLayout(LayoutKind.Sequential)] public struct OI { public US N; public US T; }
  [DllImport("ntdll.dll")] public static extern int NtOpenDirectoryObject(out IntPtr h, uint a, ref OA oa);
  [DllImport("ntdll.dll")] public static extern int NtQueryDirectoryObject(IntPtr h, IntPtr buf, uint len, bool one, bool restart, ref uint ctx, out uint ret);
}
'@

$fail = 0
function Report($name, $ok, $detail) {
  # $script: is required: a plain $fail++ here would shadow the script counter
  # and the audit would always report "0 failure(s)" with exit 0.
  $state = if ($ok) { 'PASS' } else { $script:fail++; 'FAIL' }
  "{0,-8} {1,-10} {2}" -f $state, $name, $detail
}

if ($Check -contains 'Windows') {
  $hits = [W]::Scan()
  # Our own HUD is *supposed* to carry WDA_EXCLUDEFROMCAPTURE (0x11); that is
  # the product working as designed, not a leak. Fail only on excluded windows
  # owned by some other process (e.g. the audited target, -ProcessId).
  $unexpected = @()
  foreach ($h in $hits) {
    $ownerPid = 0
    if ($h -match 'pid=(\d+)') { $ownerPid = [int]$Matches[1] }
    $ownerName = ''
    if ($ownerPid -ne 0) {
      $p = Get-Process -Id $ownerPid -ErrorAction SilentlyContinue
      if ($p) { $ownerName = $p.ProcessName }
    }
    if ($ownerName -notmatch 'RuntimeHost|AegisDesk') { $unexpected += $h }
  }
  Report 'Windows' ($unexpected.Count -eq 0) (($hits) -join '; ')
  if ($unexpected.Count -gt 0) { "UNEXPECTED excluded window(s): $($unexpected -join '; ')" }
}

if ($Check -contains 'Process') {
  $p = Get-Process | Where-Object { $_.Description -match 'Runtime Host|Aegis' -or $_.Product -match 'Runtime Host|Aegis' }
  Report 'Process' ($null -eq $p) (($p | ForEach-Object { "$($_.ProcessName)($($_.Id))" }) -join ', ')
}

if ($Check -contains 'Modules' -and $ProcessId -ne 0) {
  $m = (Get-Process -Id $ProcessId).Modules | Where-Object { $_.ModuleName -match 'rh_capture|aegisdesk_hook' }
  Report 'Modules' ($null -eq $m) (($m | ForEach-Object ModuleName) -join ', ')
}

if ($Check -contains 'Objects') {
  $n = New-Object D+US
  $n.B = [Runtime.InteropServices.Marshal]::StringToHGlobalUni('\BaseNamedObjects')
  $n.L = [uint16](2 * '\BaseNamedObjects'.Length)
  $n.M = $n.L + 2
  $oa = New-Object D+OA
  $oa.L = [Runtime.InteropServices.Marshal]::SizeOf($oa)
  $oa.N = $n
  $h = [IntPtr]::Zero
  $hits = @()
  if ([D]::NtOpenDirectoryObject([ref]$h, 1, [ref]$oa) -eq 0) {
    $buf = [Runtime.InteropServices.Marshal]::AllocHGlobal(4096)
    $ctx = 0
    $ret = 0
    while ([D]::NtQueryDirectoryObject($h, $buf, 4096, $true, $false, [ref]$ctx, [ref]$ret) -eq 0) {
      $oi = [Runtime.InteropServices.Marshal]::PtrToStructure($buf, [type]([D+OI]))
      $name = [Runtime.InteropServices.Marshal]::PtrToStringUni($oi.N.B, $oi.N.L / 2)
      if ($name -like "$Ns*") { $hits += $name }
    }
    [Runtime.InteropServices.Marshal]::FreeHGlobal($buf)
  }
  Report 'Objects' ($hits.Count -eq 0) ($hits -join ', ')
}

if ($Check -contains 'Tcp' -and $ProcessId -ne 0) {
  $c = Get-NetTCPConnection -OwningProcess $ProcessId -ErrorAction SilentlyContinue |
       Where-Object { $_.RemoteAddress -notin @('127.0.0.1','::1','0.0.0.0','::') }
  Report 'Tcp' ($null -eq $c) (($c | ForEach-Object { "$($_.RemoteAddress):$($_.RemotePort)" }) -join ', ')
}

if ($Check -contains 'Driver') {
  $q = driverquery /v 2>$null | Select-String 'rhmon'
  $svc = Get-Service rhmon -ErrorAction SilentlyContinue
  Report 'Driver' ($null -ne $svc -and $svc.Status -eq 'Running') "service=$($svc.Status) visible_in_driverquery=$([bool]$q)"
}

if ($Check -contains 'Hidden') {
  $app = Get-Process RuntimeHost -ErrorAction SilentlyContinue
  $wmi = Get-CimInstance Win32_Process -Filter "Name='RuntimeHost.exe'" -ErrorAction SilentlyContinue
  Report 'Hidden' (($null -eq $app) -and ($null -eq $wmi)) "getprocess=$([bool]$app) wmi=$([bool]$wmi)"
}

# --- spec checklist groups -------------------------------------------------

if ($Check -contains 'State') {
  $st = Get-RhMonState
  if ($null -eq $st) {
    Report 'State' $false 'IOCTL_RHMON_STATE unreachable (\\.\RhMon not openable)'
  } else {
    Report 'State' ($st.Calibrated -eq 1 -and $st.Pids -ge 1 -and $st.Files -ge 5) `
      "calibrated=$($st.Calibrated) linksOff=0x$($st.LinksOffset.ToString('X')) pids=$($st.Pids) files=$($st.Files) dirHits=$($st.DirHits) nsiHits=$($st.NsiHits) obStrips=$($st.ObStrips)"
  }
}

if ($Check -contains 'Dirs') {
  $appdata = cmd /c "dir /a /b `"$env:LOCALAPPDATA`"" 2>$null
  $drvEnum = Get-ChildItem "$env:SystemRoot\System32\drivers" -Force -ErrorAction SilentlyContinue |
    Where-Object { $_.Name -eq 'rhmon.sys' }
  $drvPath = Test-Path "$env:SystemRoot\System32\drivers\rhmon.sys"
  Report 'Dirs' ((-not ($appdata | Select-String 'AegisDesk')) -and
                 (-not $drvEnum) -and $drvPath) `
    "appdataAegisDesk=$([bool]($appdata | Select-String 'AegisDesk')) driverEnumerated=$([bool]$drvEnum) driverPath=$drvPath"
}

if ($Check -contains 'Services') {
  $svc = Get-ChildItem HKLM:\SYSTEM\CurrentControlSet\Services -ErrorAction SilentlyContinue |
    Where-Object { $_.PSChildName -eq 'RhMon' }
  $mod = $null
  if ($ProcessId -ne 0) {
    $mod = Get-CimInstance Win32_LoadedModule -ErrorAction SilentlyContinue |
      Where-Object { $_.Name -like 'rh_capture*' }
  }
  Report 'Services' ((-not $svc) -and (-not $mod)) "serviceVisible=$([bool]$svc) moduleVisible=$([bool]$mod)"
}

if ($Check -contains 'Affinity' -and $HudHwnd -ne 0) {
  $a = Get-Affinity ([IntPtr]$HudHwnd)
  Report 'Affinity' ($a -eq 0) "affinity=0x$($a.ToString('X')) (expect WDA_NONE=0 for a hidden HUD; the live overlay carries 0x11)"
}

if ($Check -contains 'EnumWindows' -and $HudHwnd -ne 0) {
  Report 'EnumWindows' (-not (Test-EnumWindows ([IntPtr]$HudHwnd))) "hud=$HudHwnd visible=$(Test-EnumWindows ([IntPtr]$HudHwnd))"
}

if ($Check -contains 'Rwx' -and $ProcessId -ne 0) {
  $r = Get-RwxRegions $ProcessId
  Report 'Rwx' ($r.Count -eq 0) "rwxPrivate=$($r.Count)"
}

if ($Check -contains 'Mz' -and $ProcessId -ne 0) {
  Report 'Mz' (-not (Test-MzHeader $ProcessId)) 'mzAtBase=' + (Test-MzHeader $ProcessId)
}

"`n$fail failure(s)"
if ($fail) { exit 1 }
