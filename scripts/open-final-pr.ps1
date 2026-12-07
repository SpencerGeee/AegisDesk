# Open the close-gaps stealth PR.
#
# Run from the repository root:
#   powershell -ExecutionPolicy Bypass -File scripts/open-final-pr.ps1
#
# Stages only the close-gaps file set so unrelated work cannot be swept in by
# `git add -A`.
param(
    [string]$Base = "main"
)
$ErrorActionPreference = "Stop"

$branch = "stealth/close-gaps"
$title = "Stealth: close remaining detection surface"
$root = (git rev-parse --show-toplevel).Trim()
Set-Location $root

& "$PSScriptRoot/build-hook.ps1"

$files = @(
    "src-tauri/Cargo.toml",
    "src-tauri/capture-hook/Cargo.toml",
    "src-tauri/capture-hook/src/hooks.rs",
    "src-tauri/capture-hook/src/shared.rs",
    "src-tauri/src/win32/inject.rs",
    "src-tauri/src/win32/hotkeys.rs",
    "src-tauri/src/session.rs",
    "src-tauri/src/lib.rs",
    "src/shared/ipc.ts",
    "src/overlay/OverlayApp.tsx",
    "src/overlay/components/AnswerStreamCard.tsx",
    "docs/HOOK.md",
    "docs/STEALTH.md",
    "bench/capture_matrix/README.md",
    "scripts/open-final-pr.ps1"
)

foreach ($f in $files) {
    if (-not (Test-Path -LiteralPath $f)) {
        throw "Missing required file: $f"
    }
}

gh auth status *> $null
if ($LASTEXITCODE -ne 0) {
    throw "GitHub CLI is not authenticated. Run: gh auth login"
}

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
if (-not (git diff --cached --quiet)) {
    $message = @'
stealth: close the remaining detection surface

- inject: add dll_present() probe, emitted as app:error and surfaced in HUD notices.
- tray icon hidden for the session, restored on close and via Ctrl+Shift+Q.
- workspace hidden on every launch; neutral runtime title via display_name().
- emit hook:status on launch and subscribe in the overlay store.
- docs and capture matrix updated with live detection surface and pre-check.
'@
    git commit -m $message
} else {
    Write-Host "No staged changes; using the branch as-is."
}

git push -u origin $branch
gh pr create --base $Base --title $title --body-file docs/HOOK.md
