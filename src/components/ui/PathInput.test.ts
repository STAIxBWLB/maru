import { describe, expect, it } from "vitest";
import { fitTail } from "./PathInput";

// One unit per code point; "..." costs 3.
const measure = (value: string) => Array.from(value).length;

describe("fitTail", () => {
  it("keeps text that already fits", () => {
    expect(fitTail("/a/b", 10, measure)).toBe("/a/b");
  });

  it("cuts from the front and keeps the tail", () => {
    expect(fitTail("/Users/me/notes.md", 11, measure)).toBe("...notes.md");
  });

  it("returns the text when even the shortest tail does not fit", () => {
    expect(fitTail("/a/b/c", 3, measure)).toBe("/a/b/c");
  });

  it("never splits a surrogate pair", () => {
    const out = fitTail("/x/😀😀😀/f", 7, measure);
    expect(out).toBe("...😀😀/f");
    expect(out).not.toMatch(/[\uD800-\uDBFF](?![\uDC00-\uDFFF])/);
  });

  it("keeps Korean paths intact", () => {
    expect(fitTail("/문서/회의록/결과.md", 8, measure)).toBe("...결과.md");
  });

  it("measures O(log n) times on a long path", () => {
    let calls = 0;
    const counted = (value: string) => {
      calls += 1;
      return measure(value);
    };
    const path = `/${"abcdefgh/".repeat(100)}file.md`;
    expect(fitTail(path, 20, counted).endsWith("file.md")).toBe(true);
    // 1 for the whole text + about log2(n) probes, far below n = ~1000.
    expect(calls).toBeLessThanOrEqual(15);
  });
});
