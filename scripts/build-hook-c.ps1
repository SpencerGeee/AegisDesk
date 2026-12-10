#requires -Version 5.1
# Builds the C capture-hook (capture-hook/*.c) into capture-hook\build\rh_capture.dll
# AND stages it as the shipped DLL (src-tauri\binaries\rh_capture.dll).
# The app dual-publishes to the v3 page (Local\AegisDesk.Capture.v3) alongside
# v2, so the C hook composites from the same frames. The Rust hook crate
# (src-tauri\capture-hook) remains in tree as the v2 fallback reference.
param([switch]$NoStage, [switch]$Debug)
$ErrorActionPreference = 'Stop'

$src = Join-Path $PSScriptRoot '..\capture-hook'
$out = Join-Path $src 'build'
$stageDir = Join-Path $PSScriptRoot '..\src-tauri\binaries'
$minhook = Join-Path $PSScriptRoot '..\src-tauri\capture-hook\vendor\minhook'
if (-not (Test-Path "$minhook\include\MinHook.h")) { throw "vendored MinHook not found at $minhook (run scripts/fetch-minhook.ps1)" }
New-Item -ItemType Directory -Force $out | Out-Null
Remove-Item "$out\*.obj" -Force -ErrorAction SilentlyContinue

$kitRoots = @("$env:ProgramFiles\Windows Kits\10", "${env:ProgramFiles(x86)}\Windows Kits\10") | Select-Object -Unique
$sdkRoot = $null; $sdkVer = $null
foreach ($root in $kitRoots) {
    if (-not (Test-Path "$root\Include")) { continue }
    $cand = Get-ChildItem "$root\Include" -Directory | Sort-Object Name -Descending |
        Where-Object { Test-Path (Join-Path $_.FullName 'um\windows.h') } | Select-Object -First 1
    if ($cand) { $sdkRoot = $root; $sdkVer = $cand.Name; break }
}
if (-not $sdkRoot) { throw 'Windows SDK headers not found' }

$msvc = (Get-ChildItem "${env:ProgramFiles(x86)}\Microsoft Visual Studio\2022\*\VC\Tools\MSVC\*" -Directory -ErrorAction SilentlyContinue |
    ForEach-Object { Join-Path $_.FullName 'bin\Hostx64\x64' } |
    Where-Object { Test-Path (Join-Path $_ 'cl.exe') } |
    Sort-Object -Descending | Select-Object -First 1)
if (-not $msvc) { throw 'MSVC x64 not found' }
$msvcRoot = Split-Path (Split-Path (Split-Path $msvc -Parent) -Parent) -Parent

# SDK um/ comes BEFORE $src so angle-includes like <dxgi.h> resolve to the SDK,
# not capture-hook\dxgi.h (quoted includes still find our headers via the
# including file's directory).
$env:INCLUDE = @(
    "$sdkRoot\Include\$sdkVer\shared",
    "$sdkRoot\Include\$sdkVer\um",
    "$sdkRoot\Include\$sdkVer\ucrt",
    $src,
    "$minhook\include",
    "$msvcRoot\include"
) -join ';'
$env:LIB = @(
    "$sdkRoot\Lib\$sdkVer\um\x64",
    "$sdkRoot\Lib\$sdkVer\ucrt\x64",
    "$msvcRoot\lib\x64"
) -join ';'

$sources = @(
    "$src\hook.c", "$src\hide.c", "$src\hud.c", "$src\d3dcomp.c", "$src\gdi.c", "$src\dxgi.c"
)
$optFlags = if ($Debug) { @('/Od', '/Zi') } else { @('/O2') }
$clArgs = @('/nologo', '/c', '/W3', '/WX', '/MD', '/D_CRT_SECURE_NO_WARNINGS') + $optFlags + $sources + @("/Fo$out\\", "/I$minhook\include")
& "$msvc\cl.exe" @clArgs
if ($LASTEXITCODE) { throw 'compile failed' }

# MinHook's hook.c would collide with capture-hook\hook.c in a shared /Fo dir;
# compile it (and friends) to distinctly-named objects.
$mhObjs = @()
foreach ($f in @('buffer.c', 'hook.c', 'trampoline.c')) {
    $o = "$out\mh_$([IO.Path]::GetFileNameWithoutExtension($f)).obj"
    $mhArgs = @('/nologo', '/c', '/W3', '/WX', '/MD', '/D_CRT_SECURE_NO_WARNINGS') + $optFlags + @("/I$minhook\include", "/Fo$o", "$minhook\src\$f")
    & "$msvc\cl.exe" @mhArgs
    if ($LASTEXITCODE) { throw "compile failed: $f" }
    $mhObjs += $o
}
$o = "$out\mh_hde64.obj"
$mhArgs = @('/nologo', '/c', '/W3', '/WX', '/MD', '/D_CRT_SECURE_NO_WARNINGS') + $optFlags + @("/I$minhook\include", "/Fo$o", "$minhook\src\hde\hde64.c")
& "$msvc\cl.exe" @mhArgs
if ($LASTEXITCODE) { throw 'compile failed: hde64.c' }
$mhObjs += $o

$linkArgs = @('/nologo', '/DLL', "/OUT:$out\rh_capture.dll", '/MACHINE:X64',
    'user32.lib', 'gdi32.lib', 'd3d11.lib', 'dxgi.lib', 'dxguid.lib',
    "$out\hook.obj", "$out\hide.obj", "$out\hud.obj", "$out\d3dcomp.obj", "$out\gdi.obj", "$out\dxgi.obj") + $mhObjs
& "$msvc\link.exe" @linkArgs
if ($LASTEXITCODE) { throw 'link failed' }

# dumpbin-free sanity: confirm x64 PE machine type via first bytes is
# unreliable; `link` was invoked with /MACHINE:X64, so this is a build of
# the right architecture by construction.
if (-not $NoStage) {
    New-Item -ItemType Directory -Force $stageDir | Out-Null
    Copy-Item "$out\rh_capture.dll" "$stageDir\rh_capture.dll" -Force
    Write-Host "staged $stageDir\rh_capture.dll (C hook is now the shipped DLL; Rust hook kept as v2 reference)"
} else {
    Write-Host "built $out\rh_capture.dll (staging skipped)"
}
