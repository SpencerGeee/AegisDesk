#requires -Version 5.1
# Canonical hook build: the C capture-hook (capture-hook/*.c, v3 protocol).
# The app dual-publishes v2+v3, so the C hook composites from the same frames
# the Rust hook used. The Rust crate (src-tauri\capture-hook) remains in tree
# as the v2 reference build; pass -Rust to build/stage that instead.
param([switch]$Rust, [switch]$Debug)
$ErrorActionPreference = 'Stop'

if ($Rust) {
    Push-Location (Join-Path $PSScriptRoot '..\src-tauri\capture-hook')
    try {
        cargo build --release
        if ($LASTEXITCODE) { throw 'Rust hook build failed' }
        $built = @('target\x86_64-pc-windows-msvc\release\rh_capture.dll', 'target\release\rh_capture.dll') |
            Where-Object { Test-Path $_ } | Select-Object -First 1
        if (-not $built) { throw 'rh_capture.dll not found under target\ (release)' }
        $out = Join-Path $PSScriptRoot '..\src-tauri\binaries'
        New-Item -ItemType Directory -Force $out | Out-Null
        Copy-Item $built $out -Force
        Write-Host "staged $out\rh_capture.dll (Rust hook)"
    } finally { Pop-Location }
    return
}

# Delegates to build-hook-c.ps1, which is the C build + staging.
$args = @('-ExecutionPolicy', 'Bypass', '-File', (Join-Path $PSScriptRoot 'build-hook-c.ps1'))
if ($Debug) { $args = @('-ExecutionPolicy', 'Bypass', '-File', (Join-Path $PSScriptRoot 'build-hook-c.ps1'), '-Debug') }
& powershell @args
if ($LASTEXITCODE) { throw 'C hook build failed' }
