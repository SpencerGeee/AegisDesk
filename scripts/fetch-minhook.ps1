# Fetch and verify the vendored MinHook sources used by aegisdesk_hook.dll.
#
# Run from the repository root:
#   powershell -ExecutionPolicy Bypass -File scripts/fetch-minhook.ps1
#
# The DLL links MinHook statically (MIT).  The files are committed to the repo so
# a normal build needs no network; this script exists to re-create them from the
# pinned upstream tag and to prove the copies were not modified.
#
# -Force re-downloads even when the vendored tree already verifies.
param(
    [switch]$Force
)
$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$version = "1.3.3"
$url = "https://github.com/TsudaKageyu/minhook/archive/refs/tags/v$version.zip"
$root = (git rev-parse --show-toplevel).Trim()
Set-Location $root

$vendor = Join-Path $root "src-tauri/capture-hook/vendor/minhook"
$archive = Join-Path ([IO.Path]::GetTempPath()) "minhook-v$version.zip"
$extract = Join-Path ([IO.Path]::GetTempPath()) "minhook-v$version"

# SHA256 of every file this script installs.  A mismatch means either the tag
# moved upstream or the download was tampered with; both must stop the build.
$expected = @{
    "include/MinHook.h"    = "90c0ebe628f33cde497edec646c13adae3f33a6b349acca2a2ea921dc34c2ad7"
    "src/buffer.c"         = "264518ef018e0b8b1b37e75be7773a9dc39d98a0d57eb705e4769d2bc5aa5f83"
    "src/buffer.h"         = "9769702bd625249e59a19ede05c84365fcc7707e1fa0e5df08df42227cee13e3"
    "src/hook.c"           = "68f8a4784cc783754ba436dcbcfd367480ab042248a89338aec8fb0954c4d6ca"
    "src/trampoline.c"     = "146215967881eec554918a34ede20db9a20b7165431a08c82ad5a7ed84c1ab93"
    "src/trampoline.h"     = "53ed9934492320617a27bfd952ffe7f5b7a4a1d09963d4512447082fe7b727b4"
    "src/hde/hde64.c"      = "338f3124469ee1278dd51d3efb4a58dad42ff215cfd9f1aa8bfd160da830f7f5"
    "src/hde/hde64.h"      = "e99aa4997bda14b534c614c3d8cb78a72c4aca91a1212c8b03ec605d1d75e36e"
    "src/hde/pstdint.h"    = "604d1cdf45c5a95bc9cf1bbf39ca05ef83013541101d34971c5cd7577e3d5247"
    "src/hde/table64.h"    = "b774446d2f110ce954fb0a710f4693c5562ddbd8d56fe84106f2ee80db8b50a2"
    "LICENSE.txt"          = "d5c2224982b0b95a16b098a561335fa93f3eaf4d0aa964b7843edb986df78dc8"
}

function Test-Vendored {
    foreach ($rel in $expected.Keys) {
        $path = Join-Path $vendor $rel
        if (-not (Test-Path -LiteralPath $path)) { return $false }
        $hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLower()
        if ($hash -ne $expected[$rel]) { return $false }
    }
    return $true
}

if (-not $Force -and (Test-Vendored)) {
    Write-Host "MinHook v$version is already vendored and verified in $vendor"
    exit 0
}

Write-Host "Downloading MinHook v$version..."
if (Test-Path -LiteralPath $archive) { Remove-Item -LiteralPath $archive -Force }
Invoke-WebRequest -Uri $url -OutFile $archive -UseBasicParsing

if (Test-Path -LiteralPath $extract) { Remove-Item -LiteralPath $extract -Recurse -Force }
Expand-Archive -LiteralPath $archive -DestinationPath $extract -Force

# The archive contains one top-level directory: minhook-<version>.
$source = Get-ChildItem -LiteralPath $extract -Directory | Select-Object -First 1
if (-not $source) { throw "Unexpected MinHook archive layout in $archive" }

foreach ($rel in $expected.Keys) {
    $from = Join-Path $source.FullName $rel
    if (-not (Test-Path -LiteralPath $from)) { throw "MinHook archive is missing $rel" }
    $to = Join-Path $vendor $rel
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $to) | Out-Null
    Copy-Item -LiteralPath $from -Destination $to -Force
    $hash = (Get-FileHash -LiteralPath $to -Algorithm SHA256).Hash.ToLower()
    if ($hash -ne $expected[$rel]) {
        throw "Hash mismatch for $rel`n  expected $($expected[$rel])`n  actual   $hash"
    }
}

Set-Content -LiteralPath (Join-Path $vendor "VERSION") -Value $version -NoNewline
Remove-Item -LiteralPath $archive -Force -ErrorAction SilentlyContinue
Remove-Item -LiteralPath $extract -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "Verified MinHook v$version into $vendor"
Write-Host "Next: powershell -ExecutionPolicy Bypass -File scripts/build-hook.ps1"
