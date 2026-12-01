import { expect, it, vi } from "vitest";
import { listMaruRules, listMaruTemplates, readMaruRule, readMaruTemplate } from "./maruDir";
import { fetchGuideline, fetchGuidelines, fetchTemplate, fetchTemplates } from "./officeLibrary";

vi.mock("./maruDir", () => ({
  listMaruRules: vi.fn(),
  listMaruTemplates: vi.fn(),
  readMaruRule: vi.fn(),
  readMaruTemplate: vi.fn(),
}));

const workspace = { workspaceRoot: "/workspace" };

it("lists and reads workspace templates without a Hub endpoint", async () => {
  vi.mocked(listMaruTemplates).mockResolvedValue([
    { name: "monthly", title: "Monthly report", docType: "report", origin: null, updatedAt: null },
    { name: "decision", title: "Approval", docType: "approval", origin: null, updatedAt: null },
  ]);
  vi.mocked(readMaruTemplate).mockResolvedValue("---\ntitle: Monthly report\n---\n\n# Findings");
  const rows = await fetchTemplates({ ...workspace, category: "formal_report" });
  expect(rows.map((row) => row.slug)).toEqual(["monthly"]);
  expect(await fetchTemplate("monthly", workspace)).toMatchObject({ body_markdown: "# Findings" });
  expect(readMaruTemplate).toHaveBeenCalledWith("/workspace", "monthly");
});

it("explains how to recover when a local template is missing", async () => {
  vi.mocked(listMaruTemplates).mockResolvedValue([]);
  await expect(fetchTemplate("missing", workspace)).rejects.toThrow(
    "Local template not found: missing. Add a template under <workspace>/.maru/templates or choose an available workspace template.",
  );
});

it("offers enabled workspace rules as local writing guidelines", async () => {
  const enabled = {
    name: "plain-language",
    title: "Plain language",
    enabled: true,
    scope: null,
    origin: null,
    updatedAt: null,
  };
  vi.mocked(listMaruRules).mockResolvedValue([enabled, { ...enabled, name: "archived", enabled: false }]);
  vi.mocked(readMaruRule).mockResolvedValue({
    ...enabled,
    relPath: ".maru/rules/plain-language.md",
    content: "---\ntitle: Plain language\n---\n\nUse concrete verbs.",
  });
  expect((await fetchGuidelines(workspace)).map((row) => row.slug)).toEqual(["plain-language"]);
  expect(await fetchGuideline("plain-language", workspace))
    .toMatchObject({ body_markdown: "Use concrete verbs.", is_current: true });
});
