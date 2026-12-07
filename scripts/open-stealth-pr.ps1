# Open the stealth-hardening PR.
#
# Run from the repository root:
#   pwsh scripts/open-stealth-pr.ps1
#
# The script refuses to run if the worktree contains changes outside the
# stealth-hardening file set, so unrelated feature work cannot be swept into
# the PR by a broad `git add -A`.
$ErrorActionPreference = "Stop"

$branch = "stealth/hardening"
$root = (git rev-parse --show-toplevel).Trim()
Set-Location $root

$files = @(
    "src-tauri/Cargo.toml",
    "src-tauri/src/lib.rs",
    "src-tauri/src/session.rs",
    "src-tauri/src/win32/bootstrap.rs",
    "src-tauri/src/win32/hotkeys.rs",
    "src-tauri/src/win32/mod.rs",
    "src-tauri/src/win32/screen_ocr.rs",
    "src-tauri/src/win32/stealth.rs",
    "docs/STEALTH.md",
    "bench/capture_matrix/README.md",
    "scripts/open-stealth-pr.ps1"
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

$branchExists = $false
git rev-parse --verify --quiet $branch *> $null
if ($LASTEXITCODE -eq 0) { $branchExists = $true }

$current = (git rev-parse --abbrev-ref HEAD).Trim()
if ($current -ne $branch) {
    if ($branchExists) {
        throw "Branch $branch already exists. Check it out and re-run, or delete it first."
    }
    git checkout -b $branch
}

$changed = @(git diff --name-only HEAD)
$untracked = @(git ls-files --others --exclude-standard)
$unexpected = @($changed + $untracked | Where-Object { $_ -and ($files -notcontains $_) } | Sort-Object -Unique)
if ($unexpected.Count -gt 0) {
    throw "Unrelated changes are present:`n$($unexpected -join "`n")`nCommit/stash them first; this script only stages the stealth-hardening set."
}

git add -- $files
if (-not (git diff --cached --quiet)) {
    $message = @'
stealth: self-healing affinity, focus preservation, DPI + WebView2 hardening

- stealth.rs: reconciler over all owned top-levels, WinEvent hook (desktop
  switch / foreground / destroy), 700ms watchdog, non-blocking re-assert,
  SWP_FRAMECHANGED on style change, MA_NOACTIVATE unless interactive,
  teardown().
- bootstrap.rs: per-monitor-v2 DPI before window creation, WebView2 flags to
  defeat NOACTIVATE throttling, fixed user-data folder, keep-awake.
- hotkeys: fallback combos on RegisterHotKey conflicts.
- ocr: jittered interval to remove the fixed CPU fingerprint.
- docs: threat model, capture matrix, operator rules.
'@
    git commit -m $message
} else {
    Write-Host "No staged changes; using the branch as-is."
}

git push -u origin $branch
gh pr create --title "Stealth hardening: self-healing capture exclusion" --body-file docs/STEALTH.md
