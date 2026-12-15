import { execFile } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
const PS = join(here, '..', 'verify-affinity.ps1');

function runFile(args) {
  return new Promise((res, rej) => {
    execFile('powershell', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', PS, ...args],
      { maxBuffer: 1 << 24, windowsHide: true },
      (e, stdout) => (e ? rej(new Error(stdout || e.message)) : res(stdout.trim())));
  });
}

export const ps = (script) => new Promise((res, rej) => {
  execFile('powershell', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-Command', script],
    { windowsHide: true, maxBuffer: 1 << 24 }, (e, out) => (e ? rej(new Error(out || e.message)) : res(out.trim())));
});

export const state = async (patchPath) => {
  const args = ['-Json'];
  if (patchPath) args.push('-SavePatch', patchPath);
  return JSON.parse(await runFile(args));
};

/** Toggle the HUD via its panic-hide hotkey (Ctrl+Shift+H toggles hidden/shown). */
export const toggleHudDirect = async () => {
  await ps(`(New-Object -ComObject WScript.Shell).SendKeys('^+h')`);
};

// ── Elevated helper RPC ──────────────────────────────────────────────────────
// Chrome launched elevated cannot start getDisplayMedia here, and medium-
// integrity SendKeys/kill against the elevated app is UIPI-blocked. So the
// harness runs medium and delegates privileged actions to elevated-helper.ps1
// (one UAC prompt). Falls back to direct commands when no daemon answers
// (e.g. the whole harness already elevated).
import { writeFile, readFile, rename } from 'node:fs/promises';
import { existsSync } from 'node:fs';

const REQ = join(here, '..', '.tmp', 'elev-req.json');
const ACK = join(here, '..', '.tmp', 'elev-ack.json');
let rpcSeq = 0;

export async function elevated(action, payload = {}, timeoutMs = 9000) {
  const id = `${Date.now()}-${process.pid}-${++rpcSeq}`;
  const tmp = `${REQ}.tmp-${process.pid}`;
  await writeFile(tmp, JSON.stringify({ id, action, ...payload }));
  // The daemon reads elev-req.json every 200 ms; rename can race its open handle.
  for (let attempt = 0; ; attempt++) {
    try {
      await rename(tmp, REQ);
      break;
    } catch (e) {
      if ((e.code === 'EPERM' || e.code === 'EBUSY') && attempt < 25) {
        await new Promise((r) => setTimeout(r, 200));
        continue;
      }
      throw e;
    }
  }
  const t0 = Date.now();
  while (Date.now() - t0 < timeoutMs) {
    try {
      const ack = JSON.parse((await readFile(ACK, 'utf8')).replace(/^﻿/, ''));
      if (ack.id === id) {
        if (!ack.ok) throw new Error(ack.out || 'elevated helper failed');
        return ack.out ?? '';
      }
    } catch (e) {
      // ENOENT (daemon cleared ack at startup) and SyntaxError (partial/BOM read) are retryable.
      if (e.code !== 'ENOENT' && !(e instanceof SyntaxError)) throw e;
    }
    await new Promise((r) => setTimeout(r, 150));
  }
  throw new Error('elevated helper timeout');
}

export const toggleHud = async () => {
  try {
    await elevated('toggle', {}, 6000);
  } catch {
    await toggleHudDirect();
  }
};

/** Kill + relaunch the app elevated (via helper when available, else direct ps). */
export async function killAndRelaunch(exePath, args) {
  try {
    await elevated('kill');
    await new Promise((r) => setTimeout(r, 2000));
    await elevated('relaunch', { exe: exePath, args });
  } catch {
    await ps(`Get-Process RuntimeHost -EA 0 | Stop-Process -Force; Start-Sleep 2; Start-Process '${exePath}'`);
  }
}

export const helperPresent = () => existsSync(ACK);

/** Force the probe's Chrome window to the OS foreground (Playwright bringToFront loses to the
 *  foreground lock). Matches by page-title hint so a user's own Chrome window is not activated. */
export async function activateForegroundChrome(titleHint = '') {
  const hint = String(titleHint).slice(0, 40).replace(/'/g, "''");
  const script =
    `$hint='${hint}'; ` +
    `$p=Get-Process chrome | Where-Object { $_.MainWindowHandle -ne 0 -and (!$hint -or $_.MainWindowTitle -like "*$hint*") } | Select-Object -First 1; ` +
    `if(-not $p){ $p=Get-Process chrome | Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -First 1 }; ` +
    `if($p){ (New-Object -ComObject WScript.Shell).AppActivate($p.Id); $p.Id }`;
  try {
    return await elevated('ps', { script }, 6000);
  } catch {
    return await ps(script);
  }
}

const psQuote = (s) => `'${String(s).replace(/'/g, "''")}'`;

export const diffPatches = async (a, b) => {
  const script = `
Add-Type -AssemblyName System.Drawing
function Load($p){ $b=[Drawing.Bitmap]::new($p); $d=$b.LockBits([Drawing.Rectangle]::new(0,0,$b.Width,$b.Height),'ReadOnly','Format32bppArgb'); $n=[Math]::Abs($d.Stride)*$b.Height; $a=New-Object byte[] $n; [Runtime.InteropServices.Marshal]::Copy($d.Scan0,$a,0,$n); $b.UnlockBits($d); @{a=$a;b=$b} }
$x=Load ${psQuote(a)}; $y=Load ${psQuote(b)}
$n=[Math]::Min($x.a.Length,$y.a.Length); $changed=0; $sum=0; $sum2=0
for($i=0;$i -lt $n;$i+=4){ $d=[Math]::Abs($x.a[$i]-$y.a[$i])+[Math]::Abs($x.a[$i+1]-$y.a[$i+1])+[Math]::Abs($x.a[$i+2]-$y.a[$i+2]); if($d -gt 24){$changed++}; $sum+=$d; $sum2+=($d*$d) }
$mean=$sum/[Math]::Max(1,($n/4)); $var=($sum2/[Math]::Max(1,($n/4)))-($mean*$mean)
@{ changed=$changed; mean=[Math]::Round($mean,2); stddev=[Math]::Round([Math]::Sqrt([Math]::Max(0,$var)),2) } | ConvertTo-Json -Compress`;
  return JSON.parse(await ps(script));
};
