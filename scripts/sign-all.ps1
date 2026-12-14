#requires -Version 5.1
<#
.SYNOPSIS
  Self-sign the app exe + capture hook DLL with a dev certificate (HVCI-aware).
.DESCRIPTION
  Creates (or reuses) CN=AegisDesk Dev in Cert:\CurrentUser\My, exports
  aegisdesk-dev.cer next to the repo root, and signs with signtool from the
  Windows SDK (located, since it is usually not on PATH).
  With -IncludeDriver: also signs binaries\rhmon.sys (and any driver\rhmon\*.sys),
  warns when HVCI/testsigning would block a test-signed driver, and runs
  scripts\driver-install.ps1.
  Complements scripts\sign-dev.ps1 (which provisions LocalMachine trusts).
#>
param([switch]$IncludeDriver)
$ErrorActionPreference = 'Stop'
$root = Join-Path $PSScriptRoot '..'

$hvci = $false
try {
  $hvci = (Get-CimInstance -ClassName Win32_DeviceGuard -Namespace root\Microsoft\Windows\DeviceGuard -ErrorAction Stop).SecurityServicesRunning -contains 2
} catch { Write-Warning "could not query HVCI state: $($_.Exception.Message)" }
Write-Host "HVCI: $hvci"

$cert = Get-ChildItem Cert:\CurrentUser\My | Where-Object { $_.Subject -like '*CN=AegisDesk Dev*' } | Select-Object -First 1
if (-not $cert) {
  $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=AegisDesk Dev' `
    -KeyUsage DigitalSignature -CertStoreLocation Cert:\CurrentUser\My `
    -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3','2.5.29.19={text}')
}
Export-Certificate -Cert $cert -FilePath (Join-Path $root 'aegisdesk-dev.cer') | Out-Null

$signtool = (Get-Command signtool -EA 0).Source
if (-not $signtool) {
  $signtool = (Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin" -Recurse -Filter signtool.exe -EA 0 |
               Where-Object FullName -match 'x64' | Sort-Object FullName -Descending | Select-Object -First 1).FullName
}
if (-not $signtool) { throw 'signtool not found (install the Windows SDK or put signtool on PATH)' }

$targets = @(
  (Join-Path $root 'src-tauri\target\release\RuntimeHost.exe'),
  (Join-Path $root 'src-tauri\binaries\rh_capture.dll')
)
if ($IncludeDriver) {
  $targets += Join-Path $root 'src-tauri\binaries\rhmon.sys'
  $targets += Get-ChildItem (Join-Path $root 'driver\rhmon\*.sys') -EA 0 | ForEach-Object FullName
}
foreach ($t in $targets) {
  if (Test-Path $t) { & $signtool sign /fd SHA256 /a /s My /n 'AegisDesk Dev' $t; Write-Host "signed $t" }
  else { Write-Warning "skipped (not found): $t" }
}
if ($IncludeDriver) {
  if ($hvci) {
    Write-Warning 'HVCI is on. Unsigned/test-signed drivers need HVCI off OR an attestation-signed build.'
    $enum = (bcdedit /enum '{current}' | Out-String)
    if ($enum -notmatch 'testsigning\s+Yes') {
      Write-Warning 'testsigning is off. Run: bcdedit /set testsigning on, then reboot.'
    }
  }
  & (Join-Path $PSScriptRoot 'driver-install.ps1')
}
