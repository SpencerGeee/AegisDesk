// Pure helpers shared by both windows (unit-tested in format.test.ts).

/** Extract `path:line` or `path:start-end` citations from model markdown. */
export function extractCitations(md: string): string[] {
  const re = /`([\w./\\-]+\.[a-z0-9]+):(\d+)(?:-(\d+))?`/gi;
  const out = new Set<string>();
  for (const m of md.matchAll(re)) out.add(m[3] ? `${m[1]}:${m[2]}-${m[3]}` : `${m[1]}:${m[2]}`);
  return [...out];
}

export interface DiffRow { left: string | null; right: string | null; kind: "same" | "del" | "add" }

/** Line-level LCS side-by-side alignment (O(n·m); falls back to naive pairing for huge files). */
export function sideBySide(before: string, after: string): DiffRow[] {
  const a = before.split("\n");
  const b = after.split("\n");
  if (a.length * b.length > 4_000_000) {
    return Array.from({ length: Math.max(a.length, b.length) }, (_, i) => ({
      left: a[i] ?? null,
      right: b[i] ?? null,
      kind: a[i] === b[i] ? "same" : a[i] === undefined ? "add" : "del",
    }));
  }
  const dp: Uint32Array[] = Array.from({ length: a.length + 1 }, () => new Uint32Array(b.length + 1));
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--) dp[i][j] = a[i] === b[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1]);
  const rows: DiffRow[] = [];
  let i = 0;
  let j = 0;
  while (i < a.length || j < b.length) {
    if (i < a.length && j < b.length && a[i] === b[j]) rows.push({ left: a[i++], right: b[j++], kind: "same" });
    else if (j < b.length && (i >= a.length || dp[i][j + 1] >= dp[i + 1][j])) rows.push({ left: null, right: b[j++], kind: "add" });
    else rows.push({ left: a[i++], right: null, kind: "del" });
  }
  return rows;
}

/** Split a multi-file unified diff into per-file sections keyed by the `+++ b/` path. */
export function splitPatch(patch: string): { file: string; body: string }[] {
  const parts: { file: string; body: string }[] = [];
  const lines = patch.split("\n");
  let cur: { file: string; body: string } | undefined;
  lines.forEach((line, i) => {
    const fileHdr = line.startsWith("--- ") && (lines[i + 1] ?? "").startsWith("+++ ");
    if (!cur || line.startsWith("diff --git ") || (fileHdr && cur.body.includes("\n@@"))) {
      cur = { file: "", body: "" };
      parts.push(cur);
    }
    if (fileHdr) cur.file = lines[i + 1].slice(4).replace(/^b\//, "");
    cur.body += line + "\n";
  });
  return parts.filter((p) => p.body.trim());
}

export const ms = (v: number | null | undefined) => (v == null ? "—" : `${Math.round(v)} ms`);
export const usd = (v: number) => `$${v.toFixed(v < 0.01 ? 5 : 3)}`;
export const ago = (t: number) => {
  const s = Math.round((Date.now() - t) / 1000);
  return s < 60 ? `${s}s ago` : s < 3600 ? `${Math.round(s / 60)}m ago` : new Date(t).toLocaleString();
};

/** Split markdown into top-level blocks (blank-line separated; fenced code kept whole). A streaming answer then only
 * re-parses its last, still-growing block while finished blocks stay memoized (streamdown's trick, no dependency). */
export function splitBlocks(md: string): string[] {
  const out: string[] = [];
  let cur: string[] = [];
  let fence = false;
  for (const line of md.split("\n")) {
    if (/^\s*(```|~~~)/.test(line)) fence = !fence;
    if (!fence && line.trim() === "") {
      if (cur.length) out.push(cur.join("\n"));
      cur = [];
      continue;
    }
    cur.push(line);
  }
  if (cur.length) out.push(cur.join("\n"));
  return out;
}
