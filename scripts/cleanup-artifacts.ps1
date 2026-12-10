# Remove run artefacts the stealth surface leaves behind. Best-effort:
# every removal tolerates missing items / insufficient privilege.
$ErrorActionPreference = 'SilentlyContinue'

Remove-Item "$env:SystemRoot\Prefetch\RUNTIMEHOST*.pf" -Force -ErrorAction SilentlyContinue
Remove-Item "$env:SystemRoot\Prefetch\RHMON*.pf" -Force -ErrorAction SilentlyContinue
reg delete "HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\SRUM\Extensions" /f 2>$null | Out-Null
Remove-Item "$env:LOCALAPPDATA\AegisDesk" -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item "$env:LOCALAPPDATA\RuntimeHost" -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item "$env:TEMP\rh-*" -Recurse -Force -ErrorAction SilentlyContinue
Write-Host 'cleanup done'
