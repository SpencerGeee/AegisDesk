import { chromium } from 'playwright';

/**
 * Open `url` maximized in the shared profile, run `fn`, then close.
 * Used for the visibility pair: the hidden reference patch must be the page
 * behind the HUD — against a flat desktop/titlebar the pixel diff can be ~0
 * even though the HUD drew correctly.
 */
export async function withBackdrop(url, profileDir, fn) {
  const ctx = await chromium.launchPersistentContext(profileDir, {
    channel: 'chrome',
    headless: false,
    ignoreDefaultArgs: ['--enable-automation'],
    args: [
      '--start-maximized',
      '--no-first-run',
      '--no-default-browser-check',
      '--disable-backgrounding-occluded-windows',
      '--disable-renderer-backgrounding',
    ],
  });
  try {
    const page = ctx.pages()[0] ?? (await ctx.newPage());
    await page.bringToFront();
    await page.goto(url, { waitUntil: 'domcontentloaded', timeout: 60000 }).catch(() => {});
    await page.waitForTimeout(1500);
    await page.bringToFront();
    return await fn();
  } finally {
    await ctx.close().catch(() => {});
  }
}

export async function captureProbe({ url, rect, desk, backend, profileDir, samples, onForeground, measure }) {
  const features = ['Translate', 'MediaRouter'];
  if (backend === 'legacy') features.push('WebRtcAllowWgcScreenCapturer');

  // launchPersistentContext: current Playwright rejects --user-data-dir on launch().
  // This also keeps logins in the shared profile across probes, as --interactive intends.
  const ctx = await chromium.launchPersistentContext(profileDir, {
    channel: 'chrome',
    headless: false,
    ignoreDefaultArgs: ['--enable-automation'],
    args: [
      '--use-fake-ui-for-media-stream',
      '--auto-accept-this-tab-capture',
      '--auto-select-desktop-capture-source=Entire screen',
      '--start-maximized',
      '--no-first-run',
      '--no-default-browser-check',
      '--disable-backgrounding-occluded-windows',
      '--disable-renderer-backgrounding',
      `--disable-features=${features.join(',')}`,
    ],
  });

  const page = ctx.pages()[0] ?? (await ctx.newPage());
  try {
  await page.bringToFront();
  await page.goto(url, { waitUntil: 'domcontentloaded', timeout: 60000 });
  await page.waitForTimeout(2500);
  await page.bringToFront();
  // OS-foreground activation (daemon): the HUD's preset watcher keys off the
  // foreground window, and CDP bringToFront alone loses to the foreground lock.
  if (onForeground) {
    const title = await page.title().catch(() => '');
    await onForeground(title).catch(() => {});
  }
  // Quiet dwell: let the HUD's OCR watcher (~~3 s period) see the platform foreground
  // and apply its preset before sampling/measuring. Polling state() during this
  // window perturbs foreground and the switch may never settle.
  await page.waitForTimeout(6000);

  const stats = await page.evaluate(async ({ rect, desk, samples }) => {
    let stream;
    for (let attempt = 1; attempt <= 3; attempt++) {
      try {
        stream = await navigator.mediaDevices.getDisplayMedia({
          video: { frameRate: 30 }, audio: false,
        });
        break;
      } catch (e) {
        if (attempt === 3) throw e;
        await new Promise((r) => setTimeout(r, 1200));
      }
    }
    const track = stream.getVideoTracks()[0];
    const s = track.getSettings();
    if (s.displaySurface && s.displaySurface !== 'monitor') {
      throw new Error(`wrong surface: ${s.displaySurface}`);
    }
    const v = document.createElement('video');
    v.muted = true; v.srcObject = stream;
    await v.play();
    await new Promise((r) => setTimeout(r, 600));

    const W = s.width, H = s.height;
    const c = document.createElement('canvas');
    c.width = W; c.height = H;
    const g = c.getContext('2d', { willReadFrequently: true });

    // desk is the virtual-desktop origin+size in physical px (verify-affinity.ps1
    // `desk`); the track may cover the whole virtual desktop or one monitor —
    // `monitor` here is the primary monitor size the WGC track is sized to.
    const kx = W / desk.w, ky = H / desk.h;
    const R = {
      x: Math.max(0, Math.round((rect.x - desk.x) * kx)),
      y: Math.max(0, Math.round((rect.y - desk.y) * ky)),
      w: Math.max(1, Math.round(rect.w * kx)),
      h: Math.max(1, Math.round(rect.h * ky)),
    };

    let magenta = 0, mean = 0, stddev = 0;
    for (let i = 0; i < samples; i++) {
      g.drawImage(v, 0, 0, W, H);
      const d = g.getImageData(R.x, R.y, R.w, R.h).data;
      let m = 0, sum = 0, sum2 = 0, n = 0;
      for (let p = 0; p < d.length; p += 4) {
        const r = d[p], gg = d[p + 1], b = d[p + 2];
        if (r > 200 && gg < 80 && b > 200) m++;
        const lum = (r + gg + b) / 3;
        sum += lum; sum2 += lum * lum; n++;
      }
      const mu = sum / n;
      magenta = Math.max(magenta, m);
      mean = mu;
      stddev = Math.sqrt(Math.max(0, sum2 / n - mu * mu));
      await new Promise((r2) => setTimeout(r2, 220));
    }
    track.stop();
    return { W, H, rectPx: R, magenta, mean: +mean.toFixed(2), stddev: +stddev.toFixed(2) };
  }, { rect, desk, samples });

  const hudWidthLogical = measure ? await measure().catch(() => null) : null;
  return { ...stats, hudWidthLogical };
  } finally {
    // Always release the profile lock, even when the probe throws mid-capture.
    await ctx.close().catch(() => {});
  }
}
