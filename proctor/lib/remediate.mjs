import { ps, state, toggleHud, killAndRelaunch } from './win.mjs';
import { existsSync } from 'node:fs';
import { resolve } from 'node:path';

// Resolve via the HUD-owning pid: short-lived `--canary` invocations are also
// RuntimeHost.exe and race/exit, which otherwise yields an empty path.
const exe = async () => {
  try {
    const s = await state();
    if (s?.hud?.pid) {
      const p = (await ps(`(Get-Process -Id ${s.hud.pid} -ErrorAction SilentlyContinue).Path`)).trim();
      if (p) return p;
    }
  } catch { /* fall through */ }
  const release = resolve('src-tauri/target/release/RuntimeHost.exe');
  return existsSync(release) ? release : '';
};

const relaunch = async (args) => {
  const p = await exe();
  if (!p) throw new Error('RuntimeHost.exe not found');
  await killAndRelaunch(p, args);
  await new Promise((r) => setTimeout(r, 6000));
};

export const FIXES = {
  AFFINITY_DROPPED: [{
    name: 'reassert-then-relaunch-require-green',
    async run() {
      await toggleHud();
      await new Promise((r) => setTimeout(r, 400));
      await toggleHud();
      await new Promise((r) => setTimeout(r, 900));
      await relaunch(['--require-green', '--mode', 'overlay']);
    },
  }],
  HOLE_IN_CAPTURE: [{
    name: 'rebuild-and-stage-hook',
    async run() {
      await ps(`powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build-hook-c.ps1`);
      await relaunch(['--mode', 'overlay']);
    },
  }],
  HOOK_NOT_STAGED: [{ name: 'stage-hook', async run() { await ps(`powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build-hook-c.ps1`); } }],
  APP_NOT_ELEVATED: [{ name: 'relaunch-elevated', async run() { await relaunch(['--mode', 'overlay']); } }],
  PRESET_MISMATCH: [{ name: 'pin-preset', async run() { /* handled in run.mjs via CDP */ } }],
  HOTKEY_CONFLICT: [{ name: 'rotate-bindings', async run() {
      await ps(`powershell -NoProfile -ExecutionPolicy Bypass -File proctor/rotate-bindings.ps1`);
  } }],
  SCALING_NOT_100: [{ name: 'warn', async run() {} }],
  MULTI_MONITOR: [{ name: 'warn', async run() {} }],
};

export async function remediate(failureClass, journal) {
  const list = FIXES[failureClass];
  if (!list) return false;
  for (const f of list) {
    try { await f.run(); journal.push(`${failureClass}: ${f.name}`); return true; }
    catch (e) { journal.push(`${failureClass}: ${f.name} FAILED ${e.message}`); }
  }
  return false;
}
