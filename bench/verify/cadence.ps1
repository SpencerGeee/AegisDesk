# Two runs must differ. Uses analyze-log plus a mean comparison.
# Record two runs first (type the same text each time), e.g.:
#   .\keylog.ps1 -Out .\run1.csv    (type, then Ctrl+C)
#   .\keylog.ps1 -Out .\run2.csv    (type again, then Ctrl+C)
#   .\cadence.ps1
param([string]$A = "$PSScriptRoot\run1.csv", [string]$B = "$PSScriptRoot\run2.csv")
$ErrorActionPreference = 'Stop'
function Mean-Delta($f) {
    $r = Import-Csv $f | Where-Object { $_.injected -eq '1' -and $_.down -eq '1' }
    $t = $r | ForEach-Object { [double]$_.t_ms }
    $d = @(); for ($i = 1; $i -lt $t.Count; $i++) { $x = $t[$i] - $t[$i-1]; if ($x -gt 0 -and $x -lt 2000) { $d += $x } }
    ($d | Measure-Object -Average).Average
}
$ma = Mean-Delta $A; $mb = Mean-Delta $B
$diff = [math]::Abs($ma - $mb) / [math]::Max($ma, 1)
Write-Host "mean A $([math]::Round($ma,1))ms  B $([math]::Round($mb,1))ms  diff $([math]::Round($diff*100,1))%"
if ($diff -lt 0.08) { Write-Host "FAIL cadence too similar" -ForegroundColor Red; exit 1 }
Write-Host "PASS" -ForegroundColor Green
