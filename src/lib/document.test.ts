import { describe, expect, it } from "vitest";
import {
  descriptionLength,
  documentDisplayName,
  labelFileStem,
  resolveDisplayLabel,
} from "./document";

describe("descriptionLength", () => {
  it("leaves out only the one line break that ends a block text", () => {
    expect(descriptionLength("가나\n다")).toBe(4);
    expect(descriptionLength("가나\n다\n")).toBe(4);
    expect(descriptionLength("가나\n다\n\n")).toBe(5);
    expect(descriptionLength("")).toBe(0);
  });
});

describe("documentDisplayName", () => {
  it("uses title by default", () => {
    expect(documentDisplayName({ title: "Project plan", relPath: "plans/project.md" }, "title")).toBe(
      "Project plan",
    );
  });

  it("uses the file name stem (without .md) in filename mode", () => {
    expect(
      documentDisplayName({ title: "Project plan", relPath: "plans/project.md" }, "filename"),
    ).toBe("project");
  });

  it("returns the title (primary) in both mode", () => {
    expect(
      documentDisplayName({ title: "Project plan", relPath: "plans/project.md" }, "both"),
    ).toBe("Project plan");
  });
});

describe("labelFileStem", () => {
  it("returns the last path segment without a trailing .md", () => {
    expect(labelFileStem("tasks/calendar/260527-1100-robotis.md")).toBe("260527-1100-robotis");
    expect(labelFileStem("260527-1100-robotis.md")).toBe("260527-1100-robotis");
  });

  it("keeps non-md extensions", () => {
    expect(labelFileStem("diagrams/flow.canvas")).toBe("flow.canvas");
  });
});

describe("resolveDisplayLabel", () => {
  const title = "RISE Y2 수정사업계획";
  const fileName = "260529-1530-rise-y2.md";

  it("title mode shows the title only", () => {
    expect(resolveDisplayLabel(title, fileName, "title")).toEqual({
      primary: title,
      secondary: null,
    });
  });

  it("filename mode shows the stem only", () => {
    expect(resolveDisplayLabel(title, fileName, "filename")).toEqual({
      primary: "260529-1530-rise-y2",
      secondary: null,
    });
  });

  it("both mode shows the title primary and filename stem secondary", () => {
    expect(resolveDisplayLabel(title, fileName, "both")).toEqual({
      primary: title,
      secondary: "260529-1530-rise-y2",
    });
  });

  it("keeps a semantic frontmatter title distinct from its filename in every mode", () => {
    const semanticTitle = "2026 제주한라대 RISE 실행계획";
    const semanticFileName = "260831-rise-plan.md";

    expect(resolveDisplayLabel(semanticTitle, semanticFileName, "title")).toEqual({
      primary: semanticTitle,
      secondary: null,
    });
    expect(resolveDisplayLabel(semanticTitle, semanticFileName, "filename")).toEqual({
      primary: "260831-rise-plan",
      secondary: null,
    });
    expect(resolveDisplayLabel(semanticTitle, semanticFileName, "both")).toEqual({
      primary: semanticTitle,
      secondary: "260831-rise-plan",
    });
  });

  it("falls back to the filename stem when the title is empty", () => {
    expect(resolveDisplayLabel("", fileName, "title")).toEqual({
      primary: "260529-1530-rise-y2",
      secondary: null,
    });
    // No duplicate secondary when primary already equals the stem.
    expect(resolveDisplayLabel("", fileName, "both")).toEqual({
      primary: "260529-1530-rise-y2",
      secondary: null,
    });
  });
});
