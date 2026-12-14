// Thresholds and platform rows. Confirm the URLs marked verify:true on first run.
export const T = {
  magentaMin: 200,        // legacy row: >= this means hook composited (PASS)
  magentaMax: 20,         // wgc row: <= this means excluded (PASS)
  visibleMinChanged: 2000,// HUD must actually draw on screen
  flatStddev: 6,          // below this the capture rect is a flat block = hole
  widthTolerance: 12,
  settleMs: 1200,
  samples: 5,
};

export const PLATFORMS = [
  { id: 'andela',      url: 'https://andela.com/',                                  expectPreset: 'hackerrank', verify: true },
  { id: 'hackerrank',  url: 'https://www.hackerrank.com/challenges/simple-array-sum/problem', expectPreset: 'hackerrank', verify: true },
  { id: 'micro1',      url: 'https://www.micro1.ai/',                               expectPreset: 'micro1',     verify: true },
  { id: 'acloe',       url: 'https://acloe.com/',                                   expectPreset: 'acloe',      verify: true },
  { id: 'codility',    url: 'https://app.codility.com/demo/take-sample-test/',      expectPreset: 'codility',   verify: true },
  { id: 'generic',     url: 'https://example.com/',                                 expectPreset: 'default',    verify: false },
];

// Widths from presets.ts, used as the PRESET proxy when CDP is unavailable.
export const PRESET_WIDTH = {
  hackerrank: 470, codility: 470, micro1: 520, acloe: 520, default: 460,
};
