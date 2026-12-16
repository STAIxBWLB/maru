import { describe, expect, it, vi } from "vitest";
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

  it("keeps the last whole cluster even when the shortest tail does not fit", () => {
    expect(fitTail("/a/b/c", 3, measure)).toBe("...c");
    expect(fitTail("/notes/👩‍💻", 4, measure)).toBe("...👩‍💻");
    expect(fitTail("é", 1, measure)).toBe("...é");
  });

  it("cuts before or after a ZWJ sequence, never inside it", () => {
    expect(fitTail("/notes/👩‍💻/f", 8, measure)).toBe("...👩‍💻/f");
    expect(fitTail("/notes/👩‍💻/f", 7, measure)).toBe(".../f");
    expect(fitTail("/notes/👩‍💻/f", 6, measure)).toBe(".../f");
  });

  it("keeps a combining mark with its base", () => {
    expect(fitTail("/notes/é/f", 7, measure)).toBe("...é/f");
    expect(fitTail("/notes/é/f", 6, measure)).toBe(".../f");
  });

  it("loads and cuts on code points without Intl.Segmenter", async () => {
    vi.resetModules();
    vi.stubGlobal("Intl", Object.create(Intl, { Segmenter: { value: undefined } }));
    try {
      const { fitTail: fallback } = await import("./PathInput");
      expect(fallback("/notes/👩‍💻/f", 6, measure)).toBe("...💻/f");
      expect(fallback("/notes/😀", 3, measure)).toBe("...😀");
    } finally {
      vi.unstubAllGlobals();
      vi.resetModules();
    }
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
    // Whole text, shortest tail and about log2(n) probes for ~1000 clusters.
    expect(calls).toBeLessThanOrEqual(15);
  });
});
