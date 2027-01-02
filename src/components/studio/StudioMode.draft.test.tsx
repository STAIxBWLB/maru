// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setError } from "../../lib/errorStore";
import { LocaleContext, registerDictionaries, t } from "../../lib/i18n";
import { en } from "../../lib/i18n/locales/en";
import { ko } from "../../lib/i18n/locales/ko";
import {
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

vi.mock("../../lib/errorStore", async (original) => ({
  ...(await original<typeof import("../../lib/errorStore")>()),
  setError: vi.fn(),
}));
// It needs a real browser; these tests are about the draft.
vi.mock("./MarkdownSourceEditor", () => ({ MarkdownSourceEditor: () => null }));
vi.mock("../RichMarkdownEditor", () => ({ RichMarkdownEditor: () => null }));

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
    vi.mocked(studioStateSave).mockImplementation(async (_workPath, state) => state);
  });

  afterEach(async () => {
    await act(async () => root.unmount());
    host.remove();
    vi.useRealTimers();
  });

  async function open(patch: Partial<StudioState>) {
    vi.mocked(studioStateRead).mockResolvedValue({ ...createInitialStudioState(note), ...patch });
    await act(async () => {
      root.render(
        <LocaleContext.Provider value={{ locale: "en", setLocale: () => {}, t: (key, vars) => t("en", key, vars) }}>
          <StudioMode
            workspaceRoot="/work"
            activeDocument={note}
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

  it.each([
    ["sections", "studio.sections.apply", apply],
    ["package", "studio.package.freeze", freeze],
    ["source", "studio.source.create", create],
  ] as const)("writes nothing in %s while an older draft may hold the header", async (step, label, write) => {
    await open({ currentStep: step, bodyDraft: `Mine\n\n${content}`, bodyIsText: undefined });
    await press(label);
    expect(write).not.toHaveBeenCalled();
    expect(setError).toHaveBeenLastCalledWith(t("en", "studio.error.olderDraft"));
    const state = await saved();
    expect([state.bodyDraft, state.bodyIsText]).toEqual([`Mine\n\n${content}`, undefined]);
  });

  it("gives a draft of the text alone after the advice was followed", async () => {
    await open({ currentStep: "source", bodyDraft: `Mine\n\n${content}`, bodyIsText: undefined });
    await press("studio.source.useActive");
    const state = await saved();
    expect([state.bodyDraft, state.bodyIsText]).toEqual(["Old\r\n", true]);
  });

  it("takes a header that Apply gave the note out of the draft", async () => {
    const draft = "---\ntitle: B\n---\nMine";
    apply.mockResolvedValue({ ...note, content: `${draft}\n` });
    await open({ currentStep: "sections", bodyDraft: draft });
    await press("studio.sections.apply");
    expect((await saved()).bodyDraft).toBe("Mine\n");

    // The note had a header: the same lines are text.
    await act(async () => root.unmount());
    root = createRoot(host);
    apply.mockResolvedValue({ ...note, content: `---\ntitle: A\n---\n${draft}\n` });
    await open({ currentStep: "sections", bodyDraft: draft });
    await press("studio.sections.apply");
    expect((await saved()).bodyDraft).toBe(draft);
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
