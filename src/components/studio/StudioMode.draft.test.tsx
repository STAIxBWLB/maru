// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LocaleContext, registerDictionaries, t } from "../../lib/i18n";
import { en } from "../../lib/i18n/locales/en";
import { ko } from "../../lib/i18n/locales/ko";
import { fetchGuidelines, fetchTemplate, fetchTemplates, type TemplateSummary } from "../../lib/officeLibrary";
import {
  STUDIO_STEPS,
  createInitialStudioState,
  studioStateList,
  studioStateRead,
  studioStateSave,
  type StudioState,
} from "../../lib/studio";
import type { DocumentPayload } from "../../lib/types";
import { StudioMode } from "./StudioMode";

vi.mock("../../lib/studio", async (original) => ({
  ...(await original<typeof import("../../lib/studio")>()),
  studioStateSave: vi.fn(),
  studioStateList: vi.fn(),
  studioStateRead: vi.fn(),
}));

vi.mock("../../lib/officeLibrary", async (original) => ({
  ...(await original<typeof import("../../lib/officeLibrary")>()),
  fetchTemplate: vi.fn(),
  fetchTemplates: vi.fn(),
  fetchGuidelines: vi.fn(async () => []),
}));
// They need a real browser; these tests are about the draft they get.
const { rich, source } = vi.hoisted(() => ({
  rich: vi.fn((_props: { value: string; textOnly?: boolean }) => null),
  source: vi.fn((_props: { value: string; onChange: (value: string) => void }) => null),
}));
vi.mock("./MarkdownSourceEditor", () => ({ MarkdownSourceEditor: source }));
vi.mock("../RichMarkdownEditor", () => ({ RichMarkdownEditor: rich }));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// The vault reader takes the header of a note with CRLF line endings for text.
const content = "---\r\ntitle: A\r\n---\r\nOld\r\n";
const note: DocumentPayload = {
  path: "/work/a.md",
  relPath: "a.md",
  title: "A",
  content,
  body: content,
  meta: {},
  fileKind: "md",
};

const template: TemplateSummary = {
  id: "t",
  slug: "t",
  title: "Plain report",
  version: 1,
  document_type_code: "report",
  document_type_category: "report" as TemplateSummary["document_type_category"],
  source: "manual",
  updated_at: "",
};

describe("the Studio draft and the header of its note", () => {
  let host: HTMLDivElement;
  let root: Root;
  const create = vi.fn();
  const apply = vi.fn();
  const freeze = vi.fn();

  beforeEach(() => {
    vi.useFakeTimers();
    vi.resetAllMocks();
    registerDictionaries({ ko, en });
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
    vi.mocked(studioStateList).mockResolvedValue([]);
    vi.mocked(fetchTemplates).mockResolvedValue([]);
    vi.mocked(fetchGuidelines).mockResolvedValue([]);
    vi.mocked(studioStateSave).mockImplementation(async (_workPath, state) => state);
  });

  afterEach(async () => {
    await act(async () => root.unmount());
    host.remove();
    vi.useRealTimers();
  });

  async function open(patch: Partial<StudioState>, activeDocument = note) {
    vi.mocked(studioStateRead).mockResolvedValue({ ...createInitialStudioState(activeDocument), ...patch });
    await act(async () => {
      root.render(
        <LocaleContext.Provider value={{ locale: "en", setLocale: () => {}, t: (key, vars) => t("en", key, vars) }}>
          <StudioMode
            workspaceRoot="/work"
            activeDocument={activeDocument}
            canCreateDocument={true}
            canModifyDocument={true}
            onCreateDocument={create}
            onApplyBody={apply}
            onFreezePackage={freeze}
          />
        </LocaleContext.Provider>,
      );
    });
  }

  async function press(label: Parameters<typeof t>[1]) {
    const button = Array.from(host.querySelectorAll("button")).find(
      (candidate) => candidate.textContent?.trim().endsWith(t("en", label)),
    );
    if (!button) throw new Error(`no button ${label}`);
    await act(async () => button.click());
  }

  async function saved(): Promise<StudioState> {
    await act(async () => vi.advanceTimersByTimeAsync(700));
    return vi.mocked(studioStateSave).mock.lastCall![1];
  }

  const enabled = () =>
    Array.from(host.querySelectorAll("button"))
      .filter((button) => !button.disabled)
      .map((button) => button.textContent?.trim());

  it.each(STUDIO_STEPS)("shows only an older draft to check, whatever step was saved (%s)", async (step) => {
    vi.mocked(fetchTemplates).mockResolvedValue([template]);
    await open({ currentStep: step, bodyDraft: `Mine\n\n${content}`, bodyIsText: false });
    // Nothing that leads to Apply, Package, Create source, a template or another step.
    expect(enabled()).toEqual(
      (["studio.save", "studio.reset", "studio.olderDraft.confirm"] as const).map((label) => t("en", label)),
    );
    expect(host.querySelector("input, textarea, select")).toBeNull();
    expect(rich).not.toHaveBeenCalled();

    // A correction that is half done does not end the wait.
    await act(async () => source.mock.lastCall![0].onChange("Mine\n\ntitle: A\n"));
    expect(enabled()).toHaveLength(3);
    const waits = await saved();
    expect([waits.bodyDraft, waits.bodyIsText, waits.currentStep]).toEqual(["Mine\n\ntitle: A\n", false, step]);

    await press("studio.olderDraft.confirm");
    expect(enabled().length).toBeGreaterThan(3);
    const state = await saved();
    expect([state.bodyDraft, state.bodyIsText, state.currentStep]).toEqual([waits.bodyDraft, true, step]);
  });

  it("closes the release status for a draft that waits", async () => {
    vi.mocked(studioStateList).mockResolvedValue([
      { docId: "b", title: "B", currentStep: "source", updatedAt: "" },
    ] as unknown as Awaited<ReturnType<typeof studioStateList>>);
    await open({ bodyDraft: "Mine" });
    await press("studio.release.title");
    expect(host.textContent).toContain(t("en", "studio.release.unfinished"));
    const b = { ...note, path: "/work/b.md", relPath: "b.md" };
    await open({ docId: "b", bodyDraft: content, bodyIsText: false }, b);
    expect(host.textContent).toContain(t("en", "studio.olderDraft.check"));
    expect(host.textContent).not.toContain(t("en", "studio.release.unfinished"));
    expect(enabled()).not.toContain(t("en", "studio.release.title"));
  });

  it("writes an older draft once the person says that it is only text, and keeps the rest", async () => {
    const hwpFields = { ...createInitialStudioState(note).hwpFields, values: { name: "Kim" } };
    const older = { bodyDraft: "Mine\n\n---\n\nmore", bodyIsText: false, hwpFields, guidelineIds: ["g"] };
    await open({ currentStep: "sections", ...older });
    expect(host.textContent).toContain(t("en", "studio.olderDraft.check"));
    expect([rich.mock.lastCall, source.mock.lastCall?.[0].value]).toEqual([undefined, older.bodyDraft]);

    await press("studio.olderDraft.confirm");
    expect(host.textContent).not.toContain(t("en", "studio.olderDraft.check"));
    expect(rich.mock.lastCall?.[0]).toMatchObject({ value: older.bodyDraft, textOnly: true });
    await press("studio.sections.apply");
    expect(apply).toHaveBeenCalledWith("/work/a.md", older.bodyDraft);
    expect(await saved()).toMatchObject({ ...older, bodyIsText: true });
  });

  describe("another draft that is opened", () => {
    // Two Korean names can give one docId.
    const other = {
      ...createInitialStudioState({ ...note, path: "/work/b.md", relPath: "b.md" }),
      bodyDraft: `Mine\n\n${content}`,
      bodyIsText: false,
    };

    async function openOther(docId: string, documentPath = "/work/b.md") {
      const source = { ...other.source, documentPath };
      vi.mocked(studioStateRead).mockResolvedValue({ ...other, docId, source });
      const row = Array.from(host.querySelectorAll("button")).find((button) => button.title === "Other draft");
      await act(async () => row!.click());
    }

    beforeEach(() => {
      vi.mocked(studioStateList).mockResolvedValue([
        { docId: "b", title: "Other draft", currentStep: "source", updatedAt: "", sourcePath: null },
      ] as unknown as Awaited<ReturnType<typeof studioStateList>>);
    });

    // The last one is the same note, whose draft waits by now.
    it.each([
      ["a", "/work/b.md"],
      ["b", "/work/b.md"],
      ["a", "/work/a.md"],
    ])("gets no result of a Package that started before (%s, %s)", async (docId, path) => {
      let finish = (_result: unknown) => {};
      freeze.mockReturnValue(new Promise((resolve) => (finish = resolve)));
      await open({ currentStep: "package", bodyDraft: "Mine" });
      await press("studio.package.freeze");
      await openOther(docId, path);
      await act(async () => finish({ document: note, snapshotPath: "/s.md", snapshotRelPath: "s.md" }));
      // Any change saves the draft.
      await press("studio.olderDraft.confirm");
      const state = await saved();
      expect([state.docId, state.bodyDraft, state.package.frozen]).toEqual([docId, other.bodyDraft, false]);
    });

    it("gets no template that was chosen before", async () => {
      let finish = (_template: unknown) => {};
      vi.mocked(fetchTemplates).mockResolvedValue([template]);
      vi.mocked(fetchTemplate).mockReturnValue(new Promise((resolve) => (finish = resolve as typeof finish)));
      await open({ currentStep: "template", bodyDraft: "Mine" });
      await act(async () =>
        host.querySelector(".studio-template-card")!.dispatchEvent(new MouseEvent("click", { bubbles: true })),
      );
      await openOther("b");
      await act(async () => finish({ ...template, body_markdown: "From the template", frontmatter_schema: {}, assets: [] }));
      expect(host.textContent).toContain(t("en", "studio.olderDraft.check"));
      await press("studio.olderDraft.confirm");
      expect((await saved()).bodyDraft).toBe(other.bodyDraft);
    });

    it("does not take the place of a change that waits to be saved", async () => {
      await open({ currentStep: "sections", bodyDraft: `Mine\n\n${content}`, bodyIsText: false });
      await press("studio.olderDraft.confirm");
      await openOther("b");
      expect(vi.mocked(studioStateSave).mock.calls.map(([, state]) => [state.docId, state.bodyIsText])).toContainEqual([
        "a",
        true,
      ]);
    });
  });

  it("takes the draft from the text of the note after Package and after Create source", async () => {
    freeze.mockResolvedValue({ document: note, snapshotPath: "/s.md", snapshotRelPath: "s.md" });
    await open({ currentStep: "package", bodyDraft: "Mine" });
    await press("studio.package.freeze");
    expect(freeze).toHaveBeenCalledWith("/work/a.md", "Mine", "A");
    expect((await saved()).bodyDraft).toBe("Old\r\n");

    create.mockResolvedValue(note);
    await act(async () => root.unmount());
    root = createRoot(host);
    await open({ currentStep: "source", bodyDraft: "Mine" });
    await press("studio.source.create");
    const state = await saved();
    expect([state.bodyDraft, state.bodyIsText]).toEqual(["Old\r\n", true]);
  });
});
