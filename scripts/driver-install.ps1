#requires -Version 5.1
$ErrorActionPreference = 'Stop'
if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole('Administrators')) { throw 'run elevated' }
$sys = Join-Path $PSScriptRoot '..\src-tauri\binaries\rhmon.sys'
if (-not (Test-Path $sys)) { throw "missing $sys" }
$dst = Join-Path $env:SystemRoot 'System32\drivers\rhmon.sys'
Copy-Item $sys $dst -Force
sc.exe create rhmon type= kernel start= demand binPath= $dst error= normal | Out-Null
sc.exe start rhmon | Out-Null
Start-Sleep 1
sc.exe query rhmon
