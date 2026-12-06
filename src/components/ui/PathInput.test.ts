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

  it("does not split a ZWJ sequence even when a mid-cluster tail measures wider", () => {
    const family = "👩\u200d❤️\u200d💋\u200d👨";
    // Shaped width: an intact cluster is 1 unit, but a broken one falls apart
    // into its parts and is wider than the whole.
    const shaped = (value: string) => {
      const broken = value.replace(family, "");
      const hasBrokenPart = /[\u200d❤️💋👩👨]/u.test(broken);
      return Array.from(value.replace(family, "x")).length + (hasBrokenPart ? 30 : 0);
    };
    expect(fitTail(`/hello/${family}/f`, 7, shaped)).toBe(`.../${family}/f`);
  });
});
