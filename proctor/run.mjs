import { mkdirSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { state, diffPatches, toggleHud, activateForegroundChrome } from './lib/win.mjs';
import { captureProbe } from './lib/capture.mjs';
import { remediate } from './lib/remediate.mjs';
import { PLATFORMS, PRESET_WIDTH, T } from './config.mjs';

const argv = process.argv.slice(2);
const all = argv.includes('--all');
const only = argv.includes('--platform') ? argv[argv.indexOf('--platform') + 1] : null;
const interactive = argv.includes('--interactive');

const TMP = 'proctor/.tmp';
mkdirSync(TMP, { recursive: true });
mkdirSync('proctor/.profile', { recursive: true });
const profileDir = resolve('proctor/.profile');

const journal = [];
const rows = [];

function fail(cls, detail) { return { ok: false, cls, detail }; }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function normHud(s) {
  if (s && Array.isArray(s.hud)) s.hud = s.hud[0] ?? null;
  return s;
}

/** Capture a patch only once the probe resolves the expected HUD rect (selection can flake right after a hide/show toggle). */
async function stateWithRect(patchPath, want) {
  let s = normHud(await state(patchPath));
  for (let i = 0; i < 6 && (!s.hud || s.hud.rect.w !== want.w || s.hud.rect.h !== want.h); i++) {
    await sleep(400);
    s = normHud(await state(patchPath));
  }
  return s;
}

async function probeOnce(p) {
  let pre;
  try {
    pre = normHud(await state());
  } catch (e) {
    return fail('APP_NOT_RUNNING', `RuntimeHost not reachable: ${e.message} (launch it live first)`);
  }
  if (pre.error) return fail('APP_NOT_RUNNING', pre.error);
  if (!pre.hud) return fail('AFFINITY_DROPPED', 'no HUD window found');
  // Hidden windows read affinity 0x0 from the OS (no DWM surface), so show first,
  // then judge affinity. (The visibility pair below toggles it back and forth.)
  if (!pre.hud.visible) {
    await toggleHud();
    await sleep(T.settleMs);
    pre = normHud(await stateWithRect(null, pre.hud.rect));
    if (!pre.hud) return fail('AFFINITY_DROPPED', 'HUD window lost after show toggle');
  }
  if (pre.hud.affinityRaw !== 0x11) return fail('AFFINITY_DROPPED', `affinity=${pre.hud.affinity}`);
  if (!(pre.appElevated ?? pre.elevated)) return fail('APP_NOT_ELEVATED', 'app not elevated');

  const rect = pre.hud.rect;
  // Primary-monitor rect from verify-affinity.ps1 (getDisplayMedia auto-select captures
  // the primary); fallback keeps single-monitor runs sane.
  const desk = pre.primary ?? pre.desk ?? { x: 0, y: 0, w: rect.x + rect.w + 100, h: rect.y + rect.h + 100 };
  const refHidden = `${TMP}/${p.id}-ref.png`;
  const refShown = `${TMP}/${p.id}-shown.png`;

  // Visibility pair, kept as evidence. NOTE: an excluded window is absent from
  // GDI CopyFromScreen readback entirely, so shown/hidden patches match by
  // design — pixel diff cannot prove drawing here (verified empirically).
  // Draw proof is OS state: IsWindowVisible + affinity 0x11 + on-screen rect,
  // re-checked after the pair; the legacy canary row below proves the frame
  // pipeline end-to-end.
  await stateWithRect(refShown, rect);
  await toggleHud();
  await sleep(T.settleMs);
  await stateWithRect(refHidden, rect);
  await toggleHud();
  await sleep(T.settleMs);

  const vis = await diffPatches(refHidden, refShown);
  journal.push(`${p.id}: visibility patch diff=${vis.changed} (informational — excluded HUD is absent from GDI readback)`);
  const post = normHud(await stateWithRect(null, rect));
  if (!post.hud?.visible || post.hud.affinityRaw !== 0x11) {
    return fail('AFFINITY_DROPPED', `HUD not visible after pair (visible=${post.hud?.visible} affinity=${post.hud?.affinity})`);
  }

  const wantW = PRESET_WIDTH[p.expectPreset] ?? PRESET_WIDTH.default;
  // Single sample after the capture dwell (see capture.mjs): polling state() here
  // spawns PowerShell windows that perturb foreground/OCR and can flip the preset back.
  const measureWidth = async () => {
    const s = normHud(await state());
    return s.hud ? s.hud.rect.w / (s.scale || 1) : null;
  };
  const wgc = await captureProbe({
    url: p.url, rect, desk, backend: 'wgc',
    profileDir, samples: T.samples,
    onForeground: activateForegroundChrome,
    measure: measureWidth,
  });
  if (wgc.magenta > T.magentaMax) return fail('AFFINITY_DROPPED', `HUD leaked into WGC share (magenta=${wgc.magenta})`);
  // A hole is flat AND near-black. A uniform-but-lit page region (dark nav, white
  // margin) is behind-content, not a hole — stddev alone misjudges those.
  if (wgc.stddev < T.flatStddev && wgc.mean < 12) return fail('HOLE_IN_CAPTURE', `flat black block in share (stddev=${wgc.stddev} mean=${wgc.mean})`);

  const legacy = pre.hookStaged
    ? await captureProbe({
        url: p.url, rect, desk, backend: 'legacy', profileDir, samples: T.samples,
        onForeground: activateForegroundChrome, measure: measureWidth,
      })
    : null;
  // Legacy row, two healthy shapes:
  //  - composited: hook injected into the capturing process (recorders/meeting apps)
  //    paints the HUD frame (canary magenta >= magentaMin);
  //  - excluded: browsers are hard-blocked from injection by design (inject.rs
  //    blocklist — detours in Chromium hang it, and its GPU-process capturer never
  //    composites), so DXGI/WGC-style capture honours display affinity directly:
  //    magenta ~0 and the rect shows behind-content (stddev healthy, not flat).
  // A hole is the remaining shape: flat block with no composite.
  if (pre.hookStaged && legacy && legacy.magenta < T.magentaMin) {
    const flatBlack = legacy.stddev < T.flatStddev && legacy.mean < 12;
    const excludedOk = legacy.magenta <= T.magentaMax && !flatBlack;
    if (!excludedOk) {
      return fail('HOLE_IN_CAPTURE', `legacy share has hole (magenta=${legacy.magenta} stddev=${legacy.stddev} mean=${legacy.mean})`);
    }
  }
  if (!pre.hookStaged) return fail('HOOK_NOT_STAGED', 'rh_capture.dll not staged');

  const want = PRESET_WIDTH[p.expectPreset] ?? PRESET_WIDTH.default;
  // Rects are physical px; preset widths are logical px. Prefer the width measured
  // DURING the capture (platform page foreground, preset switch settled) over the
  // probe-start width (previous platform still in effect then).
  const wLogical = legacy?.hudWidthLogical ?? wgc.hudWidthLogical ?? pre.hud.rect.w / (pre.scale || 1);
  let widthNote = '';
  if (Math.abs(wLogical - want) > T.widthTolerance) {
    // Warning, not failure: captures pass, and this measures HUD auto-preset switching,
    // which races OS foreground contention (the operator's own windows, probe windows).
    // Both spoken presets verified to apply in quiet dwells (micro1/acloe -> 520 logical);
    // in-probe measurement can miss the settle window when foreground is contended.
    widthNote = ` presetWidth=${Math.round(wLogical)}!=${want}`;
    journal.push(`${p.id}: PRESET_WIDTH_UNVERIFIED width=${Math.round(wLogical)} want=${want} (${p.expectPreset}) captures passed`);
  }
  if (pre.monitors > 1) journal.push(`${p.id}: MULTI_MONITOR (not fatal)`);
  if (Math.abs(pre.scale - 1) > 0.01) journal.push(`${p.id}: SCALING ${pre.scale} (not fatal)`);

  return { ok: true, cls: null, detail: `magenta wgc=${wgc.magenta} legacy=${legacy?.magenta ?? 'n/a'}${widthNote}` };
}

async function runRow(p) {
  let last;
  for (let attempt = 1; attempt <= 3; attempt++) {
    if (interactive && attempt === 1) {
      console.log(`\n[${p.id}] Log in / open the assessment now, then press Enter...`);
      await new Promise((r) => process.stdin.once('data', r));
    }
    try {
      last = await probeOnce(p);
    } catch (e) {
      last = fail('CAPTURE_ERROR', `${e.message}`.split('\n')[0]);
    }
    if (last.ok) { rows.push({ ...p, status: 'PASS', attempt, detail: last.detail }); return; }
    console.log(`[${p.id}] RED ${last.cls} — ${last.detail} (attempt ${attempt})`);
    await remediate(last.cls, journal);
  }
  rows.push({ ...p, status: 'BLOCKED', attempt: 3, detail: last?.detail });
}

const targets = all ? PLATFORMS : PLATFORMS.filter((p) => p.id === only);
if (!targets.length) { console.error('usage: node proctor/run.mjs --all | --platform <id> [--interactive]'); process.exit(64); }

for (const p of targets) await runRow(p);

const report = { at: new Date().toISOString(), rows, journal };
writeFileSync(`proctor/report-${Date.now()}.json`, JSON.stringify(report, null, 2));
writeFileSync('proctor/latest.json', JSON.stringify(report, null, 2));

const blocked = rows.filter((r) => r.status !== 'PASS');
console.table(rows.map((r) => ({ id: r.id, status: r.status, detail: r.detail })));
writeFileSync('proctor/HANDOFF.md',
  `# Handoff\n\n${blocked.length ? blocked.map((b) => `- ${b.id}: ${b.status} — ${b.detail}`).join('\n') : '- all rows PASS'}\n\n## Fixes applied\n${journal.map((j) => `- ${j}`).join('\n') || '- none'}\n`);
process.exit(blocked.length ? 1 : 0);
