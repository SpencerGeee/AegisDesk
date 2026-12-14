#requires -Version 5.1
<#
.SYNOPSIS
  HOTKEY_CONFLICT remediation for the proctor harness.
.DESCRIPTION
  Bindings are data-driven (src-tauri/bindings.toml, compiled in): rotating
  them means editing that file and rebuilding — there is no runtime registry
  to rewrite. This script therefore does the honest part of the job: it
  prints the shipped table so the conflicted action/pair is visible, then
  exits non-zero-safe (0) so the harness journals the hint instead of
  thrashing. To actually rotate: change [hide]/[peek]/... primary+fallbacks
  in src-tauri/bindings.toml, rebuild, relaunch.
#>
$ErrorActionPreference = 'Stop'
$toml = Join-Path $PSScriptRoot '..\src-tauri\bindings.toml'
if (Test-Path $toml) { Get-Content $toml } else { Write-Warning "bindings.toml not found at $toml" }
Write-Host 'rotate: edit src-tauri/bindings.toml (primary + fallbacks), rebuild, relaunch.'
