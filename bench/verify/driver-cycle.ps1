# Item 17. 20x load/unload. Aborts on BSOD (you must reboot and re-run).
# Audit is invoked with its real -Check State API in a child powershell
# (its exit 1 on findings must not terminate this script), and the match
# is 'calibrated=1': the State detail prints calibrated=0/1, and a bare
# 'Calibrated' match would pass on calibrated=0 too.
param([int]$Cycles = 20)
$ErrorActionPreference = 'Stop'
$root = Join-Path $PSScriptRoot '..\..\scripts'
for ($i = 1; $i -le $Cycles; $i++) {
    Write-Host "cycle $i/$Cycles" -ForegroundColor Cyan
    & "$root\driver-install.ps1" | Out-Null
    Start-Sleep -Milliseconds 800
    $state = & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $root 'stealth-audit.ps1') -Check State 2>$null | Out-String
    if ($state -notmatch 'calibrated=1') { Write-Host "FAIL not calibrated on cycle $i" -ForegroundColor Red; exit 1 }
    & "$root\driver-uninstall.ps1" | Out-Null
    Start-Sleep -Milliseconds 800
}
Write-Host "PASS $Cycles cycles" -ForegroundColor Green
Write-Host "Repeat with HVCI ON, then again ON a cold boot." -ForegroundColor Yellow
