#requires -Version 5.1
<#
.SYNOPSIS
  Elevated helper daemon for the proctor harness (run once, elevated).
.DESCRIPTION
  Chrome launched elevated cannot start a desktop-capture video source on this
  machine, while SendKeys/kill/relaunch against the elevated app fail at medium
  integrity (UIPI). So the harness runs at medium integrity and delegates the
  privileged actions to this daemon through a tiny file RPC in proctor/.tmp:
  win.mjs writes elev-req.json {id, action, ...}, the daemon executes and
  writes elev-ack.json {id, ok, out}. Actions: toggle, kill, relaunch, ps.
  Self-terminates after -Minutes, or when proctor/.tmp/elev-stop appears.
  When the whole harness is already elevated the daemon is unnecessary —
  win.mjs falls back to direct commands on RPC timeout.
#>
param([int]$Minutes = 30)
$ErrorActionPreference = 'Continue'
$dir = Join-Path $PSScriptRoot '.tmp'
New-Item -ItemType Directory -Force $dir | Out-Null
$reqFile = Join-Path $dir 'elev-req.json'
$ackFile = Join-Path $dir 'elev-ack.json'
$stopFile = Join-Path $dir 'elev-stop'
Remove-Item $reqFile, $ackFile, $stopFile -ErrorAction SilentlyContinue

Write-Host "elevated helper up (pid $PID), $Minutes min"
$deadline = (Get-Date).AddMinutes($Minutes)
$lastId = $null
$ws = New-Object -ComObject WScript.Shell
while ((Get-Date) -lt $deadline) {
  if (Test-Path $stopFile) { break }
  if (Test-Path $reqFile) {
    try { $req = Get-Content $reqFile -Raw | ConvertFrom-Json } catch { $req = $null }
    if ($req -and $req.id -ne $lastId) {
      $lastId = $req.id
      $ack = @{ id = $req.id; ok = $true; out = '' }
      try {
        switch ($req.action) {
          'toggle' { $ws.SendKeys('^+h') }
          'kill' { Get-Process RuntimeHost -ErrorAction SilentlyContinue | Stop-Process -Force }
          'relaunch' {
            if (@($req.args).Count -eq 0) { Start-Process $req.exe }
            else { Start-Process $req.exe -ArgumentList @($req.args) }
          }
          'ps' { $ack.out = [string](Invoke-Expression $req.script) }
          default { throw "unknown action $($req.action)" }
        }
      } catch { $ack.ok = $false; $ack.out = $_.Exception.Message }
      [System.IO.File]::WriteAllText($ackFile, ($ack | ConvertTo-Json -Compress), (New-Object System.Text.UTF8Encoding $false))
    }
  }
  Start-Sleep -Milliseconds 200
}
Write-Host 'elevated helper exiting'
