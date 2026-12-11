# Monitor mode: fixed steps run unattended; steps needing your hands print
# instructions and wait (Read-Host gates, physical actions). A step that
# exits non-zero stops the run at that step (terminal stays open).
# $KeylogSeconds bounds the key-capture window so no Ctrl+C is ever needed
# to end it (Ctrl+C would interrupt this whole script, not just the capture).
param([int]$KeylogSeconds = 300)
$ErrorActionPreference = 'Stop'
function Step([string]$name) { if ($LASTEXITCODE) { throw "$name failed (exit $LASTEXITCODE)" } }
Push-Location (Join-Path $PSScriptRoot '..\..\src-tauri')
try {
    Write-Host "=== 1 build gate ===" -ForegroundColor Cyan
    cargo clippy --tests -- -D warnings; if ($LASTEXITCODE) { throw "clippy" }
    cargo test; if ($LASTEXITCODE) { throw "tests" }
} finally { Pop-Location }
Write-Host "`n=== 2-4 keylog ===" -ForegroundColor Cyan
Write-Host "Recording for $KeylogSeconds seconds, then continuing automatically (no Ctrl+C needed)." -ForegroundColor Yellow
Write-Host "NOW: focus Notepad and trigger the type hotkey (Ctrl+Shift+V) with a long answer loaded in the HUD; repeat until the window ends. Need longer? Re-run with -KeylogSeconds 600." -ForegroundColor Yellow
& "$PSScriptRoot\keylog.ps1" -Out "$PSScriptRoot\keys.csv" -Seconds $KeylogSeconds
& "$PSScriptRoot\analyze-log.ps1" -In "$PSScriptRoot\keys.csv"; Step "analyze-log"
Write-Host "`n=== 5-7 typing behaviour ===" -ForegroundColor Cyan
& "$PSScriptRoot\type-test.ps1"; Step "type-test"
Write-Host "Now re-run type-test with -Resume after aborting mid-run." -ForegroundColor Yellow
& "$PSScriptRoot\abort-uipi.ps1"
Write-Host "`n=== 12-16 environment ===" -ForegroundColor Cyan
& "$PSScriptRoot\capture-matrix.ps1"
& "$PSScriptRoot\affinity-recovery.ps1"
& "$PSScriptRoot\hotkey-check.ps1"; Step "hotkey-check"
Write-Host "`n=== 17-19 long ===" -ForegroundColor Cyan
& "$PSScriptRoot\driver-cycle.ps1"; Step "driver-cycle"
& "$PSScriptRoot\soak.ps1"; Step "soak"
& "$PSScriptRoot\cleanup-check.ps1"; Step "cleanup-check"
Write-Host "`nALL PASS" -ForegroundColor Green
