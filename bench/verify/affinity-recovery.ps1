# Items 14 + 15. Every step must recover inside 700ms.
# Probe uses the audit's Windows scan (a window carrying
# WDA_EXCLUDEFROMCAPTURE shows up as an "EXCLUDED" row): the audit's
# Affinity group needs -HudHwnd and never prints the literal
# WDA_EXCLUDEFROMCAPTURE token. Run in a child powershell so the audit's
# exit 1 on unexpected windows cannot terminate this script.
$ErrorActionPreference = 'Stop'
$audit = Join-Path $PSScriptRoot '..\..\scripts\stealth-audit.ps1'

function Probe($label) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $ok = $false
    while ($sw.ElapsedMilliseconds -lt 5000) {
        $r = & powershell -NoProfile -ExecutionPolicy Bypass -File $audit -Check Windows 2>$null | Out-String
        if ($r -match 'EXCLUDED') { $ok = $true; break }
        Start-Sleep -Milliseconds 50
    }
    $ms = $sw.ElapsedMilliseconds
    if (-not $ok) { Write-Host "FAIL $label did not recover in 5s" -ForegroundColor Red; return $false }
    if ($ms -gt 700) { Write-Host "FAIL $label recovered in ${ms}ms (>700)" -ForegroundColor Red; return $false }
    Write-Host "PASS $label recovered in ${ms}ms" -ForegroundColor Green; $true
}

Write-Host "Set display scaling to 125%, then unplug a monitor." -ForegroundColor Yellow
Read-Host "Press Enter when done"
[void](Probe "dpi+monitor")

Write-Host "Lock (Win+L) and unlock." -ForegroundColor Yellow
Read-Host "Press Enter after unlocking"
[void](Probe "lock/unlock")

Write-Host "Open a fullscreen app, Alt+Tab away." -ForegroundColor Yellow
Read-Host "Press Enter when done"
[void](Probe "fullscreen")

Write-Host "Restarting DWM..." -ForegroundColor Yellow
taskkill /f /im dwm.exe 2>$null | Out-Null
Start-Sleep -Seconds 3
[void](Probe "dwm restart")
