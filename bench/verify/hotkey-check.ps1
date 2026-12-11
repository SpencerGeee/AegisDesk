# Item 16. The browser must keep Ctrl+Shift+C/O/A/N/S/T/H.
param([string]$Toml = (Join-Path $PSScriptRoot '..\..\src-tauri\rh.toml'))
$ErrorActionPreference = 'Stop'
$lines = Select-String -Path $Toml -Pattern 'ctrl\+shift\+(?![a-z]*alt)' -AllMatches
if (-not $lines) { Write-Host "PASS no bare Ctrl+Shift bindings" -ForegroundColor Green; exit 0 }
Write-Host "FAIL bare Ctrl+Shift bindings still present:" -ForegroundColor Red
$lines | ForEach-Object { Write-Host "  $($_.Line.Trim())" }
exit 1
