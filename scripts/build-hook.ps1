# Build aegisdesk_hook.dll and stage it where the injector looks for it.
#
# Run from the repository root:
#   powershell -ExecutionPolicy Bypass -File scripts/build-hook.ps1
#
# The hook is a standalone x64 crate (static CRT).  It is intentionally not part
# of the `src-tauri` cargo workspace, so `cargo check` in the app can never fail
# because MinHook or the hook sources do not compile.  The staged copy lands in
# `src-tauri/binaries/`, which Tauri bundles next to the executable and which
# `win32::inject` also searches during development.
#
# -Debug builds an unoptimised DLL into target/debug (same staging path).
# -SkipTests skips the unit tests (mapping math and vtable slot assertions).
param(
    [switch]$Debug,
    [switch]$SkipTests
)
$ErrorActionPreference = "Stop"

$root = (git rev-parse --show-toplevel).Trim()
Set-Location $root

$crate = Join-Path $root "src-tauri/capture-hook"
$manifest = Join-Path $crate "Cargo.toml"
$vendor = Join-Path $crate "vendor/minhook/src/hook.c"

if (-not (Test-Path -LiteralPath $manifest)) { throw "Missing hook crate: $manifest" }
if (-not (Test-Path -LiteralPath $vendor)) {
    throw "MinHook sources are missing. Run: powershell -ExecutionPolicy Bypass -File scripts/fetch-minhook.ps1"
}
if (-not (Test-Path -LiteralPath (Join-Path $crate "vendor/minhook/VERSION"))) {
    throw "MinHook VERSION marker is missing. Re-run scripts/fetch-minhook.ps1"
}

$profile = if ($Debug) { "debug" } else { "release" }

if (-not $SkipTests) {
    Write-Host "Testing hook crate..."
    & cargo test --manifest-path $manifest
    if ($LASTEXITCODE -ne 0) { throw "Hook tests failed." }
}

Write-Host "Building aegisdesk_hook.dll ($profile)..."
$cargoArgs = @("build", "--manifest-path", $manifest)
if (-not $Debug) { $cargoArgs += "--release" }
& cargo @cargoArgs
if ($LASTEXITCODE -ne 0) { throw "Hook build failed." }

$built = Join-Path $crate "target/$profile/aegisdesk_hook.dll"
if (-not (Test-Path -LiteralPath $built)) { throw "Expected DLL was not produced: $built" }

$stage = Join-Path $root "src-tauri/binaries"
New-Item -ItemType Directory -Force -Path $stage | Out-Null
$dest = Join-Path $stage "aegisdesk_hook.dll"
Copy-Item -LiteralPath $built -Destination $dest -Force

$item = Get-Item -LiteralPath $dest
$hash = (Get-FileHash -LiteralPath $dest -Algorithm SHA256).Hash.ToLower()
Write-Host ""
Write-Host "Staged $($item.FullName)"
Write-Host ("  size   {0:N0} bytes" -f $item.Length)
Write-Host "  sha256 $hash"
Write-Host ""
Write-Host "The injector finds the DLL via binaries/, AEGISDESK_HOOK_DLL, or the crate's target dir."
