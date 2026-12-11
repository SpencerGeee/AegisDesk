# Types a fixed sample into Notepad and asserts the result byte-for-byte.
# $Expected is the POST-pipeline text: stealth deslop folds typographic
# Unicode before typing (em dash -> '-', ellipsis -> '...'), so the sample
# must be written in its folded ASCII form here. See abort-uipi.ps1 item 10.
param(
    [string]$Expected = "func add(a, b) { return a + b } `r`n// it's `"quoted`" - done...`r`n",
    [int]$TimeoutSec = 240,
    [switch]$Resume
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class W {
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr FindWindow(string c, string n);
}
'@

$p = Start-Process notepad -PassThru
Start-Sleep -Milliseconds 900
$h = $p.MainWindowHandle
if ($h -eq [IntPtr]::Zero) { $h = [W]::FindWindow("Notepad", $null) }
[void][W]::SetForegroundWindow($h)

$root = [System.Windows.Automation.AutomationElement]::FromHandle($h)
$cond = New-Object System.Windows.Automation.PropertyCondition(
    [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
    [System.Windows.Automation.ControlType]::Document)
$doc = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
if (-not $doc) { throw "no Document element in Notepad" }
$tp = $doc.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)

Write-Host "`nFocus is Notepad. Press the type hotkey (Ctrl+Shift+V; Ctrl+Alt+V only if Ctrl+Shift+V was already claimed)." -ForegroundColor Yellow
Write-Host "The HUD's current answer must be the sample text. This script calls no AI and uses no quota: with quota exhausted, load an archived answer (prev/next in the HUD) and pass its exact folded text via -Expected instead." -ForegroundColor Gray
if ($Resume) { Write-Host "RESUME MODE: abort mid-run first, then re-trigger." -ForegroundColor Yellow }

$deadline = (Get-Date).AddSeconds($TimeoutSec)
$last = ""
while ((Get-Date) -lt $deadline) {
    Start-Sleep -Milliseconds 400
    $now = $tp.DocumentRange.GetText(-1)
    if ($now.Length -gt 0 -and $now -eq $last) {
        $stable = [int]$stable + 1
        if ($stable -ge 3) { break }
    } else { $stable = 0 }
    $last = $now
}

$norm = { param($s) $s -replace "`r`n", "`n" -replace "`r", "`n" }
$a = & $norm $last
$b = & $norm $Expected
if ($a -eq $b) { Write-Host "PASS exact match ($($a.Length) chars)" -ForegroundColor Green; exit 0 }
Write-Host "FAIL" -ForegroundColor Red
Write-Host "--- expected ---"; $b
Write-Host "--- actual ---"; $a
$i = 0; while ($i -lt [math]::Min($a.Length,$b.Length) -and $a[$i] -eq $b[$i]) { $i++ }
Write-Host "first divergence at $i" -ForegroundColor Red
exit 1
