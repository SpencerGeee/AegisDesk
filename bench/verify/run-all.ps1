$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..\..\src-tauri')
try {
    Write-Host "=== 1 build gate ===" -ForegroundColor Cyan
    cargo clippy --tests -- -D warnings; if ($LASTEXITCODE) { throw "clippy" }
    cargo test; if ($LASTEXITCODE) { throw "tests" }
} finally { Pop-Location }
Write-Host "`n=== 2-4 keylog ===" -ForegroundColor Cyan
& "$PSScriptRoot\keylog.ps1" -Out "$PSScriptRoot\keys.csv"
Write-Host "Type 40 words in Notepad, then Ctrl+C here." -ForegroundColor Yellow
Read-Host
& "$PSScriptRoot\analyze-log.ps1" -In "$PSScriptRoot\keys.csv"
Write-Host "`n=== 5-7 typing behaviour ===" -ForegroundColor Cyan
& "$PSScriptRoot\type-test.ps1"
Write-Host "Now re-run type-test with -Resume after aborting mid-run." -ForegroundColor Yellow
& "$PSScriptRoot\abort-uipi.ps1"
Write-Host "`n=== 12-16 environment ===" -ForegroundColor Cyan
& "$PSScriptRoot\capture-matrix.ps1"
& "$PSScriptRoot\affinity-recovery.ps1"
& "$PSScriptRoot\hotkey-check.ps1"
Write-Host "`n=== 17-19 long ===" -ForegroundColor Cyan
& "$PSScriptRoot\driver-cycle.ps1"
& "$PSScriptRoot\soak.ps1"
& "$PSScriptRoot\cleanup-check.ps1"
Write-Host "`nALL PASS" -ForegroundColor Green
