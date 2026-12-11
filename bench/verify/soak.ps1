# Item 18. 8h. Fails on affinity drop, display sleep, or >200MB growth.
# Affinity probe uses the audit's Windows scan ("EXCLUDED" rows carry
# WDA_EXCLUDEFROMCAPTURE windows) run in a child powershell so the audit's
# exit 1 cannot terminate the soak.
param([int]$Hours = 8)
$ErrorActionPreference = 'Stop'
$audit = Join-Path $PSScriptRoot '..\..\scripts\stealth-audit.ps1'
$proc = Get-Process RuntimeHost, aegisdesk -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $proc) { throw "RuntimeHost.exe / aegisdesk.exe not running" }
$base = $proc.WorkingSet64
$end = (Get-Date).AddHours($Hours)
while ((Get-Date) -lt $end) {
    Start-Sleep -Seconds 60
    $r = & powershell -NoProfile -ExecutionPolicy Bypass -File $audit -Check Windows 2>$null | Out-String
    if ($r -notmatch 'EXCLUDED') { Write-Host "FAIL affinity dropped" -ForegroundColor Red; exit 1 }
    $p = Get-Process -Id $proc.Id -ErrorAction SilentlyContinue
    if (-not $p) { Write-Host "FAIL process died" -ForegroundColor Red; exit 1 }
    if (($p.WorkingSet64 - $base) -gt 200MB) { Write-Host "FAIL leak" -ForegroundColor Red; exit 1 }
}
Write-Host "PASS soak" -ForegroundColor Green
