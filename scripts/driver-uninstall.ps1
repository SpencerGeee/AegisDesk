#requires -Version 5.1
$ErrorActionPreference = 'Stop'
if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole('Administrators')) { throw 'run elevated' }
sc.exe stop rhmon | Out-Null
sc.exe delete rhmon | Out-Null
Remove-Item (Join-Path $env:SystemRoot 'System32\drivers\rhmon.sys') -Force -ErrorAction SilentlyContinue
Write-Host 'removed'
