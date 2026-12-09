#requires -Version 5.1
$ErrorActionPreference = 'Stop'
if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole('Administrators')) { throw 'run elevated' }

$cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=Runtime Host' `
        -KeyUsage DigitalSignature -FriendlyName 'Runtime Host Dev' `
        -CertStoreLocation 'Cert:\CurrentUser\My'
$pfx = "$env:TEMP\rh-dev.pfx"
$pw = ConvertTo-SecureString -String 'rh' -Force -AsPlainText
Export-PfxCertificate -Cert $cert -FilePath $pfx -Password $pw | Out-Null
Import-PfxCertificate -FilePath $pfx -CertStoreLocation 'Cert:\LocalMachine\Root' -Password $pw | Out-Null
Import-PfxCertificate -FilePath $pfx -CertStoreLocation 'Cert:\LocalMachine\TrustedPublisher' -Password $pw | Out-Null

$signtool = (Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin" -Recurse -Filter signtool.exe |
             Where-Object FullName -match 'x64' | Sort-Object FullName -Descending | Select-Object -First 1).FullName
if (-not $signtool) { throw 'signtool not found' }

foreach ($f in @("$PSScriptRoot\..\src-tauri\binaries\rhmon.sys",
                 "$PSScriptRoot\..\src-tauri\binaries\rh_capture.dll",
                 "$PSScriptRoot\..\src-tauri\target\release\RuntimeHost.exe")) {
    if (Test-Path $f) { & $signtool sign /f $pfx /p rh /fd sha256 /tr http://timestamp.digicert.com /td sha256 $f }
}

bcdedit /set testsigning on
Write-Host 'reboot required'
