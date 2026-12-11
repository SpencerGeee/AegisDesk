# Item 19.
$ErrorActionPreference = 'Stop'
& (Join-Path $PSScriptRoot '..\..\scripts\cleanup-artifacts.ps1') | Out-Null
$hits = @()
$hits += Get-ChildItem "$env:LOCALAPPDATA" -Filter 'AegisDesk*' -ErrorAction SilentlyContinue
$hits += Get-ChildItem "$env:SystemRoot\Prefetch" -Filter 'RUNTIMEHOST*' -ErrorAction SilentlyContinue
if ($hits) { Write-Host "Residual artefacts:" -ForegroundColor Red; $hits | ForEach-Object { Write-Host "  $_" }; exit 1 }
Write-Host "PASS no artefacts" -ForegroundColor Green
