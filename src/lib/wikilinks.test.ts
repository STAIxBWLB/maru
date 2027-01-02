import { describe, expect, it } from "vitest";
import { extractOutgoingLinks, joinFrontmatter, splitFrontmatter } from "./wikilinks";

describe("splitFrontmatter", () => {
  it("returns the YAML block and body without mutating bytes", () => {
    const content = "---\ntitle: 회의\n# comment\n---\n# Body\n";

    expect(splitFrontmatter(content)).toEqual([
      "---\ntitle: 회의\n# comment\n---\n",
      "# Body\n",
    ]);
  });

  it("ends the block only at a line of its own", () => {
    const below = "---\n# mine\n---custom: keep\ngoogleTaskId: g-1\n---\n";
    for (const header of [below, "---\n---\n", "---\na: b\n--- \n", "---\na: b\n---\u0085\n", "---\r\na: b\r\n---\r\n"]) {
      expect(splitFrontmatter(`${header}Body\n\n---\nmore\n`)).toEqual([
        header,
        "Body\n\n---\nmore\n",
      ]);
    }
    for (const body of ["----\ntext\n---\n", "---\na: b\n----\n", "--- x\ntext\n---\n", "---\na: b\n---\ufeff\n"]) {
      expect(splitFrontmatter(body)).toEqual(["", body]);
    }
  });

  it("treats malformed frontmatter as body content", () => {
    const content = "---\ntitle: missing close\n# Body\n";

    expect(splitFrontmatter(content)).toEqual(["", content]);
  });
});

describe("joinFrontmatter", () => {
  it("keeps the header through two edits of a note that ends with it", () => {
    const edit = (content: string, body: string) => joinFrontmatter(splitFrontmatter(content)[0], body);
    const note = "---\ntitle: a\n---";

    expect(edit(edit(note, "A"), "AB")).toBe("---\ntitle: a\n---\nAB");
    expect(edit(note, "")).toBe(note);
  });

  it("is the reverse of splitFrontmatter", () => {
    for (const content of ["", "Body\n", "---\na: b\n---\nBody\n", "---\na: b\n---\n\nBody\n"]) {
      expect(joinFrontmatter(...splitFrontmatter(content))).toBe(content);
    }
  });
});

describe("extractOutgoingLinks", () => {
  it("extracts aliases, trims targets, dedupes, and sorts", () => {
    const links = extractOutgoingLinks(
      "[[ Project Alpha |프로젝트]] [[People/Lee]] [[Project Alpha]] [[ ]]",
    );

    expect(links).toEqual(["People/Lee", "Project Alpha"]);
  });
});
