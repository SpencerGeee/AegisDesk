#requires -Version 5.1
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..\src-tauri\capture-hook')
try {
    cargo build --release
    if ($LASTEXITCODE) { throw 'hook build failed' }
    # .cargo/config.toml pins build.target=x86_64-pc-windows-msvc, so the DLL
    # lands under target\x86_64-pc-windows-msvc\release\, not target\release\.
    $built = @('target\x86_64-pc-windows-msvc\release\rh_capture.dll', 'target\release\rh_capture.dll') |
        Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $built) { throw 'rh_capture.dll not found under target\ (release)' }
    $out = Join-Path $PSScriptRoot '..\src-tauri\binaries'
    New-Item -ItemType Directory -Force $out | Out-Null
    Copy-Item $built $out -Force
    Write-Host "staged $out\rh_capture.dll"
} finally { Pop-Location }
