import { describe, expect, it } from "vitest";
import { byId, pickPreset, scorePreset } from "./presets";

describe("pickPreset", () => {
  it("stays on the stealth-first generic for an unknown title", () => {
    const p = pickPreset("Some Random Page - Google Chrome");
    expect(p.id).toBe("default");
    expect(p.width).toBe(460);
    expect(p.opacity).toBeLessThan(0.8);
    expect(p.dock).toBe("bottom-right");
    expect(p.peekOnly).toBe(true);
    expect(p.notices).toBe(false);
    expect(p.maxChars).toBe(900);
  });

  it("a stray mention in OCR alone (1 pt) cannot flip posture", () => {
    expect(pickPreset("", "", "I was solving a LeetCode problem earlier").id).toBe("default");
  });

  it("a window-title hit (3 pts) picks the platform", () => {
    expect(pickPreset("HackerRank — Simple Array Sum").id).toBe("hackerrank");
    expect(pickPreset("micro1 interview with Zara").id).toBe("micro1");
  });

  it("a URL hit (2 pts) picks the platform", () => {
    expect(pickPreset("", "https://app.codility.com/demo/take-sample-test/").id).toBe("codility");
  });

  it("legacy single-string call still matches on the needle", () => {
    expect(pickPreset("take coding test on interviewing.io").id).toBe("interviewing");
  });

  it("scorePreset weights title > url > ocr and zeroes the default", () => {
    const hr = byId("hackerrank");
    expect(scorePreset(hr, { title: "hackerrank", url: "", ocr: "" })).toBe(3);
    expect(scorePreset(hr, { title: "", url: "hackerrank.com", ocr: "" })).toBe(2);
    expect(scorePreset(hr, { title: "", url: "", ocr: "hackerrank" })).toBe(1);
    expect(scorePreset(byId("default"), { title: "hackerrank", url: "hackerrank", ocr: "hackerrank" })).toBe(0);
  });
});
