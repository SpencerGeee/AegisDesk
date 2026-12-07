import { describe, expect, it } from "vitest";
import { useLive } from "./live";

const past = (id: string) => ({ handleId: id, question: id, text: id, sources: [], citations: [] });

describe("live answer history", () => {
  it("steps back through finished answers and returns to live", () => {
    const s = useLive.getState();
    s.reset();
    s.archive(past("a"));
    s.archive(past("b"));
    s.startAnswer({ question: "c", trigger: "typed", citations: [], handle_id: "c" }, "c");
    s.archive(past("c")); // live answer finished
    s.archive(past("c")); // dedupe
    expect(useLive.getState().past).toHaveLength(3);
    s.step(1);
    expect(useLive.getState().view).toBeNull();
    s.step(-1);
    expect(useLive.getState().view).toBe(1);
    s.step(-1);
    s.step(-1);
    expect(useLive.getState().view).toBe(0);
    s.step(1);
    s.step(1);
    expect(useLive.getState().view).toBeNull();
    s.startAnswer({ question: "d", trigger: "typed", citations: [], handle_id: "d" }, "d");
    s.step(-1);
    expect(useLive.getState().view).toBe(2); // d still streaming → newest past is c
  });
});
