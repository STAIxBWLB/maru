import { beforeEach, expect, it, vi } from "vitest";
import { readDocument } from "../api";
import type { EditorTab } from "../editorTabsStore";
import { setError } from "../errorStore";
import { rescanWorkspaceEntries } from "../workspaceStore";
import { generateGraphEntries } from "./fixtures";
import { refreshGraphDocuments } from "./refresh";

vi.mock("../api", () => ({ readDocument: vi.fn() }));
vi.mock("../workspaceStore", () => ({ rescanWorkspaceEntries: vi.fn() }));
vi.mock("../errorStore", () => ({ setError: vi.fn() }));
vi.mock("../editorTabsStore", () => ({
  getEditorTabsState: () => ({ tabs }),
  mapDocTabs: (update: (tab: EditorTab) => EditorTab) => { tabs = tabs.map(update); },
}));

const [entry, other] = generateGraphEntries(2, 1);
const tab: EditorTab = {
  id: "note", workspacePath: "/vault", visibility: "private", entry, draftContent: "before",
  document: { ...entry, content: "before", body: "before", meta: {}, revision: "old" },
};
let tabs: EditorTab[];

beforeEach(() => {
  vi.resetAllMocks();
  tabs = [tab];
  vi.mocked(rescanWorkspaceEntries).mockResolvedValue([{ ...entry, title: "updated" }]);
  vi.mocked(readDocument).mockResolvedValue({ ...tab.document, content: "after", body: "after", revision: "new" });
});

it("updates clean tabs including a nested vault open in its parent workspace", async () => {
  tabs = [tab, { ...tab, workspacePath: "/parent" }, { ...tab, entry: other, workspacePath: "/else" },
    { ...tab, draftContent: "dirty" }];
  await refreshGraphDocuments("/vault");
  expect(readDocument).toHaveBeenCalledTimes(2);
  for (const row of tabs.slice(0, 2)) {
    expect(row).toMatchObject({ document: { revision: "new" }, draftContent: "after", entry: { title: "updated" } });
  }
  expect(tabs[2].draftContent).toBe("before");
  expect(tabs[3].draftContent).toBe("dirty");
});

it("cannot replace an edit made during the IPC read", async () => {
  vi.mocked(readDocument).mockImplementationOnce(async () => {
    tabs = [{ ...tab, draftContent: "typed" }];
    return { ...tab.document, content: "after" };
  });
  await refreshGraphDocuments("/vault");
  expect(tabs[0]).toMatchObject({ draftContent: "typed", document: { revision: "old" } });
});

it("distinguishes a failed refresh from a failed link", async () => {
  vi.mocked(rescanWorkspaceEntries).mockRejectedValueOnce(new Error("unavailable"));
  await refreshGraphDocuments("/vault");
  expect(tabs[0]).toBe(tab);
  expect(setError).toHaveBeenCalledWith(expect.stringContaining("link was saved"));
});
