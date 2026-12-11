# Item 8 + 9. Elevated target must refuse; UAC must abort with a named reason.
$ErrorActionPreference = 'Stop'
Write-Host "`n[8] Launch Notepad ELEVATED, focus it, press the type hotkey." -ForegroundColor Yellow
Write-Host "    EXPECT: 'target runs elevated; relaunch AegisDesk as administrator'" -ForegroundColor Gray
Read-Host "    Press Enter once you have seen the message"

Write-Host "`n[9] Focus Notepad, press the type hotkey, then trigger UAC immediately." -ForegroundColor Yellow
Write-Host "    EXPECT: abort naming the secure desktop, no partial garbage" -ForegroundColor Gray
Read-Host "    Press Enter once you have seen the message"

# Built from char codes: the `u{2019} escape form is PowerShell 6+ only and
# renders literally under Windows PowerShell 5.1.
$sample10 = 'a' + [char]0x2019 + 'b' + [char]0x2014 + 'c' + [char]0x2026 + 'd' + [char]0x00D7
Write-Host "`n[10] Type this into Notepad via the hotkey: `"$sample10`"" -ForegroundColor Yellow
Write-Host "    EXPECT: a'b-c...dx  (pure ASCII)" -ForegroundColor Gray
Read-Host "    Press Enter once verified"

Write-Host "`n[11] Repeat the type-test against each editor:" -ForegroundColor Yellow
@('Notepad','VS Code','a plain textarea','Monaco (HackerRank)','Google Docs') | ForEach-Object {
    Write-Host "    - $_" -ForegroundColor Gray
}
Write-Host "    EXPECT: exact source text in all five; Docs must not double quotes" -ForegroundColor Gray
Read-Host "    Press Enter once all five pass"
Write-Host "`nPASS" -ForegroundColor Green
