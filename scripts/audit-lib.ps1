# Helpers for scripts/stealth-audit.ps1. Dot-source, do not execute directly.
# Everything here reports what it actually observed; Test-Composite in
# particular never fabricates a pass.

if (-not ([System.Management.Automation.PSTypeName]'AuditNative').Type) {
Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class AuditNative {
  [DllImport("user32.dll")] public static extern bool GetWindowDisplayAffinity(IntPtr h, out uint a);
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("kernel32.dll", SetLastError=true)] public static extern IntPtr OpenProcess(uint a, bool b, int pid);
  [DllImport("kernel32.dll", SetLastError=true)] public static extern bool CloseHandle(IntPtr h);
  [DllImport("kernel32.dll", SetLastError=true)] public static extern bool ReadProcessMemory(IntPtr p, IntPtr addr, byte[] dst, int len, out IntPtr read);
  [DllImport("kernel32.dll", SetLastError=true)] public static extern UIntPtr VirtualQueryEx(IntPtr p, IntPtr addr, out MBI mbi, UIntPtr len);
  [StructLayout(LayoutKind.Sequential)] public struct MBI {
    public UIntPtr BaseAddress; public UIntPtr AllocationBase; public uint AllocationProtect;
    public UIntPtr RegionSize; public uint State; public uint Protect; public uint Type; }
  [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
  public static extern bool DeviceIoControl(IntPtr h, uint code, byte[] inp, uint inLen, byte[] outp, uint outLen, out uint done, IntPtr ov);
  [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
  public static extern IntPtr CreateFile(string name, uint access, uint share, IntPtr sa, uint disp, uint flags, IntPtr tmpl);
}
'@
}

function Get-Affinity([IntPtr]$Hwnd) {
    $a = [uint32]0
    if ([AuditNative]::GetWindowDisplayAffinity($Hwnd, [ref]$a)) { return $a }
    return [uint32]::MaxValue
}

function Test-EnumWindows([IntPtr]$Hwnd) {
    $found = $false
    $cb = [AuditNative+EnumProc]{ param($h, $l) if ($h -eq $Hwnd) { $script:_enumFound = $true }; return $true }
    $script:_enumFound = $false
    [AuditNative]::EnumWindows($cb, [IntPtr]::Zero) | Out-Null
    return $script:_enumFound
}

function Get-RwxRegions([int]$Pid) {
    $regions = @()
    $proc = [AuditNative]::OpenProcess(0x0410, $false, $Pid) # QUERY_INFORMATION|VM_READ
    if ($proc -eq [IntPtr]::Zero) { return $regions }
    try {
        $addr = [UIntPtr]::Zero
        $size = [UIntPtr]([Runtime.InteropServices.Marshal]::SizeOf([type][AuditNative+MBI]))
        while ($true) {
            $mbi = New-Object AuditNative+MBI
            $r = [AuditNative]::VirtualQueryEx($proc, [IntPtr]$addr.ToUInt64(), [ref]$mbi, $size)
            if ($r -eq [UIntPtr]::Zero) { break }
            $prot = $mbi.Protect -band 0xFF
            $exec = ($prot -band 0xF0) -ne 0
            $write = ($prot -band 0x08) -ne 0 -or ($prot -band 0x04) -ne 0
            if ($exec -and $write -and $mbi.Type -eq 0x20000 -and ($mbi.Protect -band 0x100) -eq 0) {
                $regions += $mbi.BaseAddress.ToUInt64()
            }
            $next = $mbi.BaseAddress.ToUInt64() + $mbi.RegionSize.ToUInt64()
            if ($next -le $addr.ToUInt64()) { break }
            $addr = [UIntPtr]$next
        }
    } finally { [AuditNative]::CloseHandle($proc) | Out-Null }
    return $regions
}

function Test-MzHeader([int]$Pid) {
    $p = Get-Process -Id $Pid -ErrorAction SilentlyContinue
    if (-not $p -or -not $p.Modules -or $p.Modules.Count -eq 0) { return $false }
    $base = $p.Modules[0].BaseAddress
    $proc = [AuditNative]::OpenProcess(0x0410, $false, $Pid)
    if ($proc -eq [IntPtr]::Zero) { return $false }
    try {
        $buf = New-Object byte[] 2
        $read = [IntPtr]::Zero
        if (-not [AuditNative]::ReadProcessMemory($proc, $base, $buf, 2, [ref]$read)) { return $false }
        return ($buf[0] -eq 0x4D -and $buf[1] -eq 0x5A)
    } finally { [AuditNative]::CloseHandle($proc) | Out-Null }
}

function Get-RhMonState {
    # IOCTL_RHMON_STATE = CTL_CODE(FILE_DEVICE_UNKNOWN, 0x806, METHOD_BUFFERED, FILE_ANY_ACCESS)
    $h = [AuditNative]::CreateFile('\\.\RhMon', 0xC0000000, 3, [IntPtr]::Zero, 3, 0, [IntPtr]::Zero)
    if ($h -eq [IntPtr]::new(-1)) { return $null }
    try {
        $buf = New-Object byte[] 32
        $done = [uint32]0
        if (-not [AuditNative]::DeviceIoControl($h, 0x00222018, $null, 0, $buf, 32, [ref]$done, [IntPtr]::Zero)) { return $null }
        if ($done -lt 32) { return $null }
        return @{
            Enabled = [BitConverter]::ToUInt32($buf, 0);  Pids = [BitConverter]::ToUInt32($buf, 4)
            Files = [BitConverter]::ToUInt32($buf, 8);    DirHits = [BitConverter]::ToUInt32($buf, 12)
            NsiHits = [BitConverter]::ToUInt32($buf, 16); ObStrips = [BitConverter]::ToUInt32($buf, 20)
            LinksOffset = [BitConverter]::ToUInt32($buf, 24); Calibrated = [BitConverter]::ToUInt32($buf, 28)
        }
    } finally { [AuditNative]::CloseHandle($h) | Out-Null }
}

$script:CanaryApp = $null
function Set-Canary([bool]$On) {
    # Drives the app's --canary dev hook (main.rs): paints an 8x8 magenta
    # block into the v3 slot when the app has a live session. Locates the
    # running RuntimeHost.exe first; falls back to the release binary path.
    $app = $script:CanaryApp
    if (-not $app) {
        $proc = Get-Process RuntimeHost -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($proc) {
            try { $app = $proc.Path } catch { }
        }
        if (-not $app) { $app = Join-Path $PSScriptRoot '..\src-tauri\target\release\RuntimeHost.exe' }
        $script:CanaryApp = $app
    }
    if (-not (Test-Path $app)) { Write-Warning "Set-Canary: RuntimeHost.exe not found ($app)"; return $false }
    & $app --canary $(if ($On) { '1' } else { '0' }) 2>$null | Out-Null
    return ($LASTEXITCODE -eq 0)
}

function Test-CanaryPixels([string]$Path) {
    if (-not (Test-Path $Path)) { return $false }
    Add-Type -AssemblyName System.Drawing -ErrorAction SilentlyContinue
    try {
        $bmp = [System.Drawing.Bitmap]::FromFile($Path)
        try {
            for ($y = 0; $y -lt $bmp.Height; $y += 2) {
                for ($x = 0; $x -lt $bmp.Width; $x += 2) {
                    $c = $bmp.GetPixel($x, $y)
                    if ($c.R -gt 240 -and $c.G -lt 20 -and $c.B -gt 240) { return $true }
                }
            }
            return $false
        } finally { $bmp.Dispose() }
    } catch { return $false }
}

function Test-Composite {
    param([Parameter(Mandatory)][ValidateSet('BitBlt','DxgiDup','Wgc','PrintWindow')][string]$Mode,
          [IntPtr]$Hwnd = [IntPtr]::Zero)
    # Real WGC harness: OBS "Windows 10 (1903)" capture is a genuine
    # Windows.Graphics.Capture session. Fails closed (never a stub pass)
    # when OBS or ffmpeg is missing. BitBlt/PrintWindow capture a real
    # window from this process via PrintWindow. DxgiDup cannot be driven
    # externally without a DXGI duplication session of our own, so it
    # still reports failure honestly.
    if ($Mode -eq 'DxgiDup') {
        Write-Warning "Test-Composite -Mode DxgiDup needs a hooked target process doing its own duplication; cannot drive it from the audit process"
        return $false
    }
    if ($Mode -eq 'Wgc') {
        $obs = @(
            'C:\Program Files\obs-studio\bin\64bit\obs64.exe',
            (Join-Path $env:ProgramFiles 'obs-studio\bin\64bit\obs64.exe'),
            (Join-Path ${env:ProgramFiles(x86)} 'obs-studio\bin\64bit\obs64.exe')
        ) | Where-Object { Test-Path $_ } | Select-Object -First 1
        if (-not $obs) { Write-Warning 'Test-Composite Wgc: OBS not found - WGC unproven (FAIL, not pass)'; return $false }
        if (-not (Get-Command ffmpeg -ErrorAction SilentlyContinue)) { Write-Warning 'Test-Composite Wgc: ffmpeg not on PATH - cannot extract frame (FAIL, not pass)'; return $false }
        $dir = Join-Path $env:TEMP ("audit-" + [guid]::NewGuid().ToString('N'))
        New-Item -ItemType Directory -Force $dir | Out-Null
        $png = Join-Path $dir 'shot.png'
        $p = $null
        try {
            $p = Start-Process $obs -ArgumentList @('--collection','audit','--scene','wgc','--startrecording','--minimize-to-tray') -PassThru -WorkingDirectory (Split-Path $obs)
            Start-Sleep -Seconds 4
            if ($p.HasExited) { Write-Warning 'Test-Composite Wgc: OBS exited immediately (check profile/scene)'; return $false }
            Set-Canary $true | Out-Null
            Start-Sleep -Seconds 3
            Set-Canary $false | Out-Null
            Start-Sleep -Milliseconds 800
            $mkv = Get-ChildItem "$env:USERPROFILE\Videos" -Filter '*.mkv' -ErrorAction SilentlyContinue |
                   Sort-Object LastWriteTime -Descending | Select-Object -First 1
            if (-not $mkv) { Write-Warning 'Test-Composite Wgc: no recording found under Videos'; return $false }
            & ffmpeg -y -sseof -1 -i $mkv.FullName -frames:v 1 $png 2>$null | Out-Null
            return (Test-CanaryPixels $png)
        } finally {
            if ($p -and -not $p.HasExited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
            Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
    if ($Mode -eq 'BitBlt') {
        # Real screen BitBlt of the primary display while the canary is up.
        $dir = Join-Path $env:TEMP ("audit-" + [guid]::NewGuid().ToString('N'))
        New-Item -ItemType Directory -Force $dir | Out-Null
        $png = Join-Path $dir 'shot.png'
        try {
            Add-Type -AssemblyName System.Drawing -ErrorAction SilentlyContinue
            if (-not (Set-Canary $true)) { return $false }
            try {
                Start-Sleep -Milliseconds 300
                $bmp = New-Object System.Drawing.Bitmap 1920,1080
                $g = [System.Drawing.Graphics]::FromImage($bmp)
                try { $g.CopyFromScreen(0,0,0,0,$bmp.Size); $bmp.Save($png) }
                finally { $g.Dispose(); $bmp.Dispose() }
                return (Test-CanaryPixels $png)
            } finally { Set-Canary $false | Out-Null }
        } finally { Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue }
    }
    if ($Hwnd -eq [IntPtr]::Zero) { return $false }
    Add-Type -AssemblyName System.Drawing -ErrorAction SilentlyContinue
    try {
        Add-Type @'
using System; using System.Runtime.InteropServices; using System.Drawing; using System.Drawing.Imaging;
public static class Cap {
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("gdi32.dll")] public static extern IntPtr CreateCompatibleDC(IntPtr dc);
  [DllImport("gdi32.dll")] public static extern IntPtr CreateCompatibleBitmap(IntPtr dc, int w, int h);
  [DllImport("gdi32.dll")] public static extern bool DeleteDC(IntPtr dc);
  [DllImport("gdi32.dll")] public static extern bool DeleteObject(IntPtr o);
  [DllImport("user32.dll")] public static extern IntPtr GetDC(IntPtr h);
  [DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr h, IntPtr dc);
  public struct RECT { public int Left, Top, Right, Bottom; }
  public static bool HasMagenta(IntPtr hwnd) {
    RECT r; if (!GetWindowRect(hwnd, out r)) return false;
    int w = r.Right - r.Left, h = r.Bottom - r.Top; if (w <= 0 || h <= 0) return false;
    IntPtr dc = GetDC(hwnd); if (dc == IntPtr.Zero) return false;
    IntPtr mem = CreateCompatibleDC(dc); if (mem == IntPtr.Zero) { ReleaseDC(hwnd, dc); return false; }
    IntPtr bmp = CreateCompatibleBitmap(dc, w, h); if (bmp == IntPtr.Zero) { DeleteDC(mem); ReleaseDC(hwnd, dc); return false; }
    IntPtr old = IntPtr.Zero;
    // select bitmap via SelectObject
    old = SelectObject(mem, bmp);
    bool ok = PrintWindow(hwnd, mem, 2);
    SelectObject(mem, old);
    bool found = false;
    if (ok) {
      using (Bitmap b = Bitmap.FromHbitmap(bmp)) {
        for (int y = 0; y < b.Height && !found; y += 4)
          for (int x = 0; x < b.Width; x += 4) {
            Color c = b.GetPixel(x, y);
            if (c.R > 240 && c.G < 30 && c.B > 240) { found = true; break; }
          }
      }
    }
    DeleteObject(bmp); DeleteDC(mem); ReleaseDC(hwnd, dc);
    return found;
  }
  [DllImport("gdi32.dll")] public static extern IntPtr SelectObject(IntPtr dc, IntPtr o);
}
'@ -ErrorAction SilentlyContinue
        return [Cap]::HasMagenta($Hwnd)
    } catch { return $false }
}
