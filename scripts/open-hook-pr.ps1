# Open the capture-hook PR.
#
# Run from the repository root:
#   powershell -ExecutionPolicy Bypass -File scripts/open-hook-pr.ps1
#
# By default the PR targets `main`.  Pass -Base to stack it on an overlay branch:
#   powershell -ExecutionPolicy Bypass -File scripts/open-hook-pr.ps1 -Base feat/overlay-v2
#
# The script stages only the capture-hook file set, so unrelated work cannot be
# swept into the PR by a broad `git add -A`.  Anything already committed on the
# branch is left alone.
param(
    [string]$Base = "main"
)
$ErrorActionPreference = "Stop"

$branch = "stealth/capture-hook"
$title = "Capture hook: user-mode BitBlt/DXGI compositing"
$root = (git rev-parse --show-toplevel).Trim()
Set-Location $root

$files = @(
    ".gitignore",
    "src-tauri/Cargo.toml",
    "src-tauri/src/lib.rs",
    "src-tauri/src/session.rs",
    "src-tauri/src/win32/bootstrap.rs",
    "src-tauri/src/win32/capture.rs",
    "src-tauri/src/win32/inject.rs",
    "src-tauri/src/win32/mod.rs",
    "src-tauri/capture-hook",
    "src/shared/types.ts",
    "src/shared/stores/live.ts",
    "src/overlay/OverlayApp.tsx",
    "src/overlay/components/ControlPill.tsx",
    "docs/HOOK.md",
    "docs/STEALTH.md",
    "bench/capture_matrix/README.md",
    "scripts/fetch-minhook.ps1",
    "scripts/build-hook.ps1",
    "scripts/open-hook-pr.ps1"
)

foreach ($f in @("docs/HOOK.md", "src-tauri/capture-hook/Cargo.toml", "src-tauri/src/win32/capture.rs", "src-tauri/src/win32/inject.rs")) {
    if (-not (Test-Path -LiteralPath $f)) { throw "Missing required file: $f" }
}

gh auth status *> $null
if ($LASTEXITCODE -ne 0) { throw "GitHub CLI is not authenticated. Run: gh auth login" }

$current = (git rev-parse --abbrev-ref HEAD).Trim()
if ($current -ne $branch) {
    $exists = $false
    git rev-parse --verify --quiet $branch *> $null
    if ($LASTEXITCODE -eq 0) { $exists = $true }
    if ($exists) {
        throw "Branch $branch already exists. Check it out and re-run, or delete it first."
    }
    git checkout -b $branch
}

git add -- $files

# Guard against the file list quietly widening (e.g. a renamed package directory).
function Test-Allowed([string]$path) {
    foreach ($f in $files) {
        if ($path -eq $f -or $path.StartsWith($f + "/") -or $path.StartsWith($f + "\") -or $f.StartsWith($path + "/")) {
            return $true
        }
    }
    return $false
}

$staged = @(git diff --cached --name-only)
$unexpected = @($staged | Where-Object { $_ -and -not (Test-Allowed $_) })
if ($unexpected.Count -gt 0) {
    throw "Staged files outside the capture-hook set:`n$($unexpected -join "`n")"
}

if (-not (git diff --cached --quiet)) {
    $message = @'
capture hook: user-mode BitBlt/DXGI compositing

- hud_capture.rs: WebView2 CapturePreview publisher (renderer-level, so display
  affinity is never cleared); PNG -> straight BGRA -> shared page.
- capture.rs: seqlock page with two BGRA frame slots + fault counter for the DLL.
- capture-hook/: standalone x64 cdylib, vendored MinHook v1.3.3 (MIT).
  Detours gdi32!BitBlt/StretchBlt, user32!PrintWindow, and the COM slots for
  IDXGIOutput1::DuplicateOutput / IDXGIOutputDuplication::AcquireNextFrame.
  Composites the published HUD (clipped, scaled, premultiplied) into memory DCs
  and DXGI staging textures; never paints screen DCs.
- inject.rs: jittered visible-window sweep, per-pid claim, elevation reporting,
  target/blocklist overrides.
- session/lib: arm the capture publisher and injector before the first show,
  publish geometry on move/resize/DPI, idle it on close; expose hook status to
  the HUD pill.
- docs/HOOK.md + matrix rows 8-10 now require composited HUD parity.
'@
    git commit -m $message
} else {
    Write-Host "No staged changes; using the branch as-is."
}

git push -u origin $branch
gh pr create --base $Base --title $title --body-file docs/HOOK.md
