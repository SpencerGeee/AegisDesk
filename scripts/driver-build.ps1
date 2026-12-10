#requires -Version 5.1
$ErrorActionPreference = 'Stop'

# Locate a WDK: Windows Kits may live under either Program Files root, and
# only a WDK install has the km\ headers/libs this build needs (the SDK
# alone is not enough). The original sketch hard-coded
# "$env:ProgramFiles\Windows Kits\10", which does not exist on machines
# where the Kits were installed under Program Files (x86).
# Override with RH_WDK_ROOT=<kits root containing Include\ and Lib\>,
# e.g. an extracted Microsoft.Windows.WDK.x64 NuGet package's content dir.
$kitRoots = @()
if ($env:RH_WDK_ROOT) { $kitRoots += $env:RH_WDK_ROOT }
$kitRoots += @("$env:ProgramFiles\Windows Kits\10", "${env:ProgramFiles(x86)}\Windows Kits\10")
$kitRoots = $kitRoots | Select-Object -Unique
$wdk = $null; $ver = $null
foreach ($root in $kitRoots) {
    if (-not (Test-Path "$root\Include")) { continue }
    $cand = Get-ChildItem "$root\Include" -Directory | Sort-Object Name -Descending |
        Where-Object { Test-Path (Join-Path $_.FullName 'km\ntifs.h') } | Select-Object -First 1
    if ($cand) { $wdk = $root; $ver = $cand.Name; break }
}
if (-not $wdk) { throw 'WDK not found (no km\ntifs.h under any Windows Kits root). Install the Windows Driver Kit for your SDK version (or set RH_WDK_ROOT), then re-run.' }

# SDK shared/um/ucrt (winioctl.h etc. live in the SDK, not the WDK package).
$sdkRoot = $null; $sdkVer = $null
foreach ($root in $kitRoots) {
    if (-not (Test-Path "$root\Include")) { continue }
    $cand = Get-ChildItem "$root\Include" -Directory | Sort-Object Name -Descending |
        Where-Object { (Test-Path (Join-Path $_.FullName 'um\winioctl.h')) -or (Test-Path (Join-Path $_.FullName 'shared\winioctl.h')) } | Select-Object -First 1
    if ($cand) { $sdkRoot = $root; $sdkVer = $cand.Name; break }
}
if (-not $sdkRoot) { throw 'Windows SDK headers not found (no winioctl.h in um/shared). Install the Windows SDK, then re-run.' }

# NOTE: a recursive `-Directory -Filter cl.exe` search can never match (cl.exe
# is a file); probe the known toolset layout directly instead.
$msvc = (Get-ChildItem "${env:ProgramFiles(x86)}\Microsoft Visual Studio\2022\*\VC\Tools\MSVC\*" -Directory -ErrorAction SilentlyContinue |
    ForEach-Object { Join-Path $_.FullName 'bin\Hostx64\x64' } |
    Where-Object { Test-Path (Join-Path $_ 'cl.exe') } |
    Sort-Object -Descending | Select-Object -First 1)
if (-not $msvc) { throw 'MSVC x64 not found' }
# cl.exe lives at <msvc-root>\bin\Hostx64\x64; root is three levels up.
$msvcRoot = Split-Path (Split-Path (Split-Path $msvc -Parent) -Parent) -Parent

# cl.exe invoked bare (no vcvars) needs INCLUDE/LIB for CRT/UCRT/SDK headers.
$env:INCLUDE = @(
    "$wdk\Include\$ver\km",
    "$wdk\Include\$ver\shared",
    "$sdkRoot\Include\$sdkVer\shared",
    "$sdkRoot\Include\$sdkVer\um",
    "$sdkRoot\Include\$sdkVer\ucrt",
    "$msvcRoot\include"
) -join ';'
$env:LIB = @(
    "$wdk\Lib\$ver\km\x64",
    "$sdkRoot\Lib\$sdkVer\um\x64",
    "$sdkRoot\Lib\$sdkVer\ucrt\x64",
    "$msvcRoot\lib\x64"
) -join ';'

$src = Join-Path $PSScriptRoot '..\driver\rhmon'
$out = Join-Path $PSScriptRoot '..\driver\out'
New-Item -ItemType Directory -Force $out | Out-Null
# link below globs $out\*.obj — stale objects from older source sets must not link in.
Remove-Item "$out\*.obj" -Force -ErrorAction SilentlyContinue

& "$msvc\cl.exe" /nologo /c /W4 /WX /GS- /kernel /D_KERNEL /D_AMD64_ /DAMD64 /DWIN32=100 /D_WIN64 /DNT=1 /DNTDDI_VERSION=0x0A000007 `
  /Fo"$out\\" "$src\Driver.c" "$src\Hide.c" "$src\FsFilter.c" "$src\Nsi.c" "$src\Reg.c"
if ($LASTEXITCODE) { throw 'compile failed' }

& "$msvc\link.exe" /nologo /DRIVER /SUBSYSTEM:NATIVE /OUT:"$out\rhmon.sys" /ENTRY:DriverEntry /MACHINE:X64 `
  /LIBPATH:"$wdk\Lib\$ver\km\x64" "$out\*.obj" ntoskrnl.lib hal.lib wdm.lib BufferOverflowK.lib
if ($LASTEXITCODE) { throw 'link failed' }

# Best effort: catalog for the INF path (sc.exe direct install does not need it).
$inf2cat = Get-ChildItem "$wdk\bin\$ver" -Recurse -Filter Inf2Cat.exe -ErrorAction SilentlyContinue |
    Sort-Object { $_.FullName -notmatch 'x64' } | Select-Object -First 1
if ($inf2cat) {
    Copy-Item "$src\rhmon.inf" $out -Force
    & $inf2cat.FullName /driver:$out /os:10_X64 2>$null | Out-Null
    if ($LASTEXITCODE -ne 0) { Write-Warning 'Inf2Cat failed; rhmon.cat not generated (direct service install still works)' }
}

New-Item -ItemType Directory -Force (Join-Path $PSScriptRoot '..\src-tauri\binaries') | Out-Null
Copy-Item "$out\rhmon.sys" "$PSScriptRoot\..\src-tauri\binaries\rhmon.sys" -Force
Write-Host 'built rhmon.sys'
