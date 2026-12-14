#requires -Version 5.1
<#
.SYNOPSIS
  Stable randomized identity, run once per install.
.DESCRIPTION
  Updates the [identity] table in src-tauri/rh.toml: exe_name, a fresh
  Win32Window<hex> window_class and display_name. Existing keys (dll_name,
  driver_name, window_title, rotate_ms) are preserved — [identity] in this
  repo is consumed with that wider schema. With -Apply, also copies the
  release exe to the new name and stamps product/file description via rcedit
  when available. Safe to re-run; re-running re-randomizes.
#>
param([string]$Name, [switch]$Apply)

$ErrorActionPreference = 'Stop'
$root = Join-Path $PSScriptRoot '..'
$toml = Join-Path $root 'src-tauri\rh.toml'
if (-not (Test-Path $toml)) { throw "rh.toml not found at $toml" }

if (-not $Name) {
  $w = 'runtime','host','agent','desk','core','shell'
  $Name = ($w | Get-Random) + (Get-Random -Min 100 -Max 999)
}
$Name = $Name -replace '[^\w-]', ''
if (-not $Name) { throw 'identity name is empty after sanitizing' }

$windowClass = "Win32Window$([guid]::NewGuid().ToString('N').Substring(0,8))"

$text = Get-Content $toml -Raw
$block = @"
[identity]
exe_name      = "$Name.exe"
dll_name      = "rh_capture.dll"
driver_name   = "rhmon.sys"
window_class  = "$windowClass"
display_name  = "$Name"
window_title  = ["Settings", "Untitled - Notepad", "Mail"]
rotate_ms     = 0   # 0 for exam sessions (no identity rotation)
"@

if ($text -match '(?ms)^\[identity\].*?(?=^\[|\z)') {
  # Preserve any [identity] keys this script does not own (forward-compat):
  # captured, then re-appended if the canonical block lacks them.
  $existing = $Matches[0]
  $extra = @()
  foreach ($line in ($existing -split "`r?`n")) {
    if ($line -match '^\s*([A-Za-z_]+)\s*=' -and @('exe_name','dll_name','driver_name','window_class','display_name','window_title','rotate_ms') -notcontains $Matches[1]) {
      $extra += $line
    }
  }
  $replacement = $block + ($(if ($extra.Count) { "`r`n" + ($extra -join "`r`n") } else { '' }))
  $text = [regex]::Replace($text, '(?ms)^\[identity\].*?(?=^\[|\z)', $replacement + "`r`n")
} else {
  $text = $text.TrimEnd() + "`r`n`r`n$block`r`n"
}
Set-Content $toml $text -Encoding UTF8

if ($Apply) {
  $exe = Join-Path $root 'src-tauri\target\release\RuntimeHost.exe'
  if (Test-Path $exe) {
    Copy-Item $exe (Join-Path (Split-Path $exe) "$Name.exe") -Force
    if (Get-Command rcedit -EA 0) { rcedit "$exe" --set-product-name $Name --set-file-description $Name }
  } else {
    Write-Warning "release exe not found at $exe (build first); rh.toml updated only"
  }
}
Write-Host "identity -> $Name (window_class $windowClass)"
