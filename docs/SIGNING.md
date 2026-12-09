# Signing

## Path A — dev, free, 10 minutes

    powershell -File scripts/sign-dev.ps1
    reboot

Then disable Memory Integrity:
`HKLM\SYSTEM\CurrentControlSet\Control\DeviceGuard\Scenarios\HypervisorEnforcedCodeIntegrity\Enabled = 0`, reboot.

Test-mode watermark is present. HVCI off is visible in `Win32_DeviceGuard`.

## Path B — attestation, no watermark, HVCI stays on

1. EV code-signing cert (~$250–450/yr), Partner Center hardware account.
2. `signtool sign /fd sha256 /f ev.pfx /p <pw> rhmon.sys`
3. `Inf2Cat /driver:driver\out /os:10_X64,10_NI_X64`
4. `MakeCab` the inf/cat/sys into `rhmon.cab`
5. Submit at partner.microsoft.com → Hardware → attestation.
6. Replace `rhmon.sys` with the signed package.

## DSEO vs this

DSEO does three things: `bcdedit /set testsigning on`, self-signed cert + embed, watermark patch.
It is not scriptable, has no Win11 watermark support, and requires UAC disabled.
`scripts/sign-dev.ps1` replaces the first two; the watermark is accepted or avoided via Path B.
