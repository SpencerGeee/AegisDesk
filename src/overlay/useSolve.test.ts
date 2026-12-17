import { describe, expect, it } from "vitest";
import { questionScore, screenText, screenTitle, solveGate } from "./useSolve";

describe("solveGate", () => {
  const problemText = "Given an array, count elements greater than the previous average. Example 1: Input: [1, 2, 3] Output: 1. Constraints: n <= 10^5";
  it("blocks listing/dashboard pages even with cue words", () => {
    expect(solveGate("Dashboard | HackerRank", problemText, 5)).toBe(false);
    expect(solveGate("Software Engineer Prep Kit | HackerRank", problemText, 5)).toBe(false);
  });
  it("allows a problem page with example/constraint furniture", () => {
    expect(solveGate("Count Elements Greater Than Previous Average | HackerRank", problemText, 4)).toBe(true);
  });
  it("allows very high scores without markers, blocks low without", () => {
    expect(solveGate("Some Problem | HackerRank", "no markers here at all just words", 6)).toBe(true);
    expect(solveGate("Some Problem | HackerRank", "no markers here at all just words", 3)).toBe(false);
  });
  it("questionScore still ranks real questions", () => {
    expect(questionScore("Given an array, what is the output?")).toBeGreaterThanOrEqual(3);
    expect(questionScore("hello there friend")).toBeLessThan(3);
  });
  it("screenTitle reads window_title", () => {
    expect(screenTitle({ window_title: "X | HackerRank", text: "abc" })).toBe("X | HackerRank");
    expect(screenTitle({ text: "abc" })).toBe("");
    expect(screenText({ text: "abc" })).toBe("abc");
  });
});
