# Asserts hold times and interval distribution. Exit 1 on failure.
param([string]$In = "$PSScriptRoot\keys.csv")
$ErrorActionPreference = 'Stop'
if (-not (Test-Path $In)) { throw "no log at $In" }

$rows = Import-Csv $In | Where-Object { $_.injected -eq '1' }
if ($rows.Count -lt 40) { throw "only $($rows.Count) injected events" }

$down = @{}; $holds = @(); $deltas = @(); $prevDown = $null
foreach ($r in $rows) {
    $t = [double]$r.t_ms; $vk = $r.vk
    if ($r.down -eq '1') {
        $down[$vk] = $t
        if ($null -ne $prevDown) { $deltas += ($t - $prevDown) }
        $prevDown = $t
    } elseif ($down.ContainsKey($vk)) {
        $holds += ($t - $down[$vk]); $down.Remove($vk)
    }
}
if ($holds.Count -lt 20) { throw "only $($holds.Count) hold samples" }

$fail = @()
$minH = ($holds | Measure-Object -Minimum).Minimum
$maxH = ($holds | Measure-Object -Maximum).Maximum
$distinct = ($holds | ForEach-Object { [math]::Round($_, 0) } | Sort-Object -Unique).Count
if ($minH -lt 25) { $fail += "min hold $([math]::Round($minH,1))ms < 25" }
if ($maxH -gt 110) { $fail += "max hold $([math]::Round($maxH,1))ms > 110" }
if ($distinct -lt 15) { $fail += "only $distinct distinct hold values (quantised)" }

$b = @{}
foreach ($d in $deltas) {
    if ($d -le 0 -or $d -gt 2000) { continue }
    $k = [math]::Floor($d / 5) * 5
    if (-not $b.ContainsKey($k)) { $b[$k] = 0 }
    $b[$k]++
}
$total = ($b.Values | Measure-Object -Sum).Sum
Write-Host "`nInter-key delta histogram (5ms buckets, n=$total):" -ForegroundColor Cyan
foreach ($k in ($b.Keys | Sort-Object)) {
    $pct = [math]::Round(100.0 * $b[$k] / $total, 1)
    Write-Host ("{0,5}-{1,-5} {2,5}  {3}%" -f $k, ($k + 4), $b[$k], $pct)
}
# A flat 10ms floor shows as >25% of samples in the 10-14 bucket.
$tenBucket = 0
foreach ($k in $b.Keys) { if ($k -ge 5 -and $k -le 14) { $tenBucket += $b[$k] } }
if ($total -gt 0 -and ($tenBucket / $total) -gt 0.25) {
    $fail += "10-14ms bucket holds $([math]::Round(100.0*$tenBucket/$total,1))% (floor not removed)"
}

Write-Host "`nholds: min $([math]::Round($minH,1)) max $([math]::Round($maxH,1)) distinct $distinct" -ForegroundColor Cyan
if ($fail.Count) { $fail | ForEach-Object { Write-Host "FAIL $_" -ForegroundColor Red }; exit 1 }
Write-Host "PASS" -ForegroundColor Green
