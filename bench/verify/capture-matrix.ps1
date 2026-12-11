# Items 12 + 13. Drives the existing audit harness twice.
# The audit takes -Check (not -Group) and has no Composite/BitBlt/Wgc groups:
# composite on/off is the [composite] enabled toggle in src-tauri\rh.toml,
# and the BitBlt/WGC rows are the manual capture protocol in
# bench\capture_matrix\README.md. This script records the audit's
# window-affinity scan for both composite states around that manual pass.
# The audit is run in a child powershell so its exit 1 on findings cannot
# terminate this script before the prompts.
param([string]$Report = "$PSScriptRoot\capture-matrix.txt")
$ErrorActionPreference = 'Stop'
$audit = Join-Path $PSScriptRoot '..\..\scripts\stealth-audit.ps1'
if (-not (Test-Path $audit)) { throw "stealth-audit.ps1 not found" }

"=== composite OFF (HUD must be ABSENT from BitBlt/DXGI captures too) ===" | Out-File $Report -Encoding utf8
"(set [composite] enabled = false in src-tauri\rh.toml, restart the HUD, run the BitBlt/DXGI rows of bench\capture_matrix\README.md)" | Out-File $Report -Append -Encoding utf8
& powershell -NoProfile -ExecutionPolicy Bypass -File $audit -Check Windows 2>&1 | Out-File $Report -Append -Encoding utf8
Write-Host "Rows written. Verify every capture row reports the HUD ABSENT, then press Enter." -ForegroundColor Yellow
Read-Host

"`n=== composite ON (WGC rows ABSENT, legacy rows PRESENT) ===" | Out-File $Report -Append -Encoding utf8
"(set [composite] enabled = true in src-tauri\rh.toml, restart the HUD, re-run the legacy rows of bench\capture_matrix\README.md)" | Out-File $Report -Append -Encoding utf8
& powershell -NoProfile -ExecutionPolicy Bypass -File $audit -Check Windows 2>&1 | Out-File $Report -Append -Encoding utf8
Write-Host "Rows written to $Report. Legacy present, WGC absent = PASS." -ForegroundColor Green
