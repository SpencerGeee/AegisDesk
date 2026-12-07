import { describe, expect, it } from "vitest";
import { extractCitations, sideBySide, splitBlocks, splitPatch } from "./format";
import { EMPTY_STREAM, reduceToken } from "./ipc";

describe("format helpers", () => {
  it("splits streamed markdown into blocks, keeping fenced code whole", () => {
    expect(splitBlocks("# A\n\n- x\n- y\n\n```ts\nconst a = 1;\n\nconst b = 2;\n```\n\ntail")).toEqual([
      "# A",
      "- x\n- y",
      "```ts\nconst a = 1;\n\nconst b = 2;\n```",
      "tail",
    ]);
  });

  it("extracts file:line citations", () => {
    expect(extractCitations("see `src/db/mod.rs:12` and `a/b.ts:3-9` and `x`")).toEqual(["src/db/mod.rs:12", "a/b.ts:3-9"]);
  });

  it("aligns side-by-side diffs", () => {
    const rows = sideBySide("a\nb\nc", "a\nB\nc");
    expect(rows.map((r) => r.kind)).toEqual(["same", "add", "del", "same"]);
    expect(rows.filter((r) => r.kind === "same").length).toBe(2);
  });

  it("splits multi-file patches, ignoring removed '-- ' lines", () => {
    const p = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n--- removed sql comment\n+y\n--- a/z\n+++ b/z\n@@ -1 +1 @@\n-q\n+r\n";
    const parts = splitPatch(p);
    expect(parts.map((x) => x.file)).toEqual(["x", "z"]);
  });

  it("reduces token stream events", () => {
    let s = reduceToken(EMPTY_STREAM, { handle_id: "h", delta_text: "Hel", is_final: false, usage: null, error: null, provider: "Gemini" });
    s = reduceToken(s, { handle_id: "h", delta_text: "lo", is_final: true, usage: { input_tokens: 1, cached_tokens: 0, output_tokens: 2, cost_usd: 0 }, error: null, provider: null });
    expect(s.text).toBe("Hello");
    expect(s.done).toBe(true);
    expect(s.provider).toBe("Gemini");
    expect(s.usage?.output_tokens).toBe(2);
  });
});
