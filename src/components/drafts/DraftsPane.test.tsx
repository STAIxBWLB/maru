// @vitest-environment jsdom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LocaleContext, t as translate, type Locale } from "../../lib/i18n";
import "../../lib/i18n/testing";
import type { DraftDocument, DraftEntry, VaultEntry } from "../../lib/types";
import type { DraftGraphFocusRequest } from "../../lib/draftGraphRelations";
import { DraftsPane } from "./DraftsPane";

vi.mock("../../lib/api", () => ({
  createScratchpadIdea: vi.fn(),
  getDraftsPromoteDefaultDir: vi.fn(),
  isTauri: () => false,
  listDrafts: vi.fn(),
  listScratchpad: vi.fn(),
  readDraft: vi.fn(),
  readScratchpadDocument: vi.fn(),
  saveDraft: vi.fn(),
  saveScratchpadDocument: vi.fn(),
  setDraftStatus: vi.fn(),
  transitionScratchpadIdea: vi.fn(),
  discardDraft: vi.fn(),
  createDraft: vi.fn(),
  listAiMissions: vi.fn().mockResolvedValue([]),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn().mockResolvedValue(true) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn().mockResolvedValue(() => {}) }));
// Ingestion and the ideation lifecycle own their own mission plumbing; they are
// covered by taskIngestionGuard.test.ts and would otherwise pull the whole agent
// surface in.
const mockIdeationGenerate = vi.hoisted(() => vi.fn());
const mockPendingIdeaPaths = vi.hoisted(() => new Set<string>());
vi.mock("./useIdeationDrafts", () => ({
  useIdeationDrafts: () => ({
    pendingIdeaPaths: mockPendingIdeaPaths,
    generate: mockIdeationGenerate,
  }),
}));

import {
  createDraft,
  createScratchpadIdea,
  getDraftsPromoteDefaultDir,
  listDrafts,
  listScratchpad,
  readDraft,
  readScratchpadDocument,
  saveDraft,
  saveScratchpadDocument,
  setDraftStatus,
  transitionScratchpadIdea,
} from "../../lib/api";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const DRAFT: DraftEntry = {
  id: "d1",
  kind: "task",
  title: "예산 검토 준비",
  status: "in-review",
  source: "claude",
  originRefs: [],
  bodyPath: ".maru/drafts/d1/body.md",
  createdAt: "2026-07-30T00:00:00Z",
  updatedAt: "2026-07-30T00:00:00Z",
};

const SECOND_DRAFT: DraftEntry = { ...DRAFT, id: "d2", title: "회의 준비" };

const DOC: DraftDocument = { ...DRAFT, content: "원래 본문" };

function localeValue(locale: Locale) {
  return {
    locale,
    setLocale: () => {},
    t: (key: string, vars?: Record<string, string | number>) => translate(locale, key, vars),
  };
}

let root: Root | null = null;
let container: HTMLElement | null = null;

async function render(options: {
  entries?: VaultEntry[];
  activeTab?: "ideas" | "gap";
  onTabChange?: (tab: "ideas" | "gap") => void;
  onOpenInGraph?: (request: DraftGraphFocusRequest) => void;
  onExitReferenceFocus?: () => void;
  layout?: { draftsListWidth: number };
  onLayoutChange?: (patch: { draftsListWidth?: number }) => void;
} = {}): Promise<HTMLElement> {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(
      <LocaleContext.Provider value={localeValue("ko")}>
        <DraftsPane
          workPath="/w"
          entries={options.entries}
          skills={[]}
          defaultRuntime="claude"
          agents={[]}
          ai={{
            defaultRuntime: "claude",
            classifierRuntime: "inherit",
            taskIngestMinImportance: "medium",
            permissionMode: "plan",
            commandOverrides: { claude: null, codex: null, kimi: null, kiro: null },
            extra: {},
          }}
          taskIngestMinImportance="low"
          onTaskIngestMinImportanceChange={() => {}}
          onConfirmApproval={async () => "approval-1"}
          onOpenOfficeAi={() => {}}
          activeTab={options.activeTab ?? "ideas"}
          onTabChange={options.onTabChange ?? (() => {})}
          gapPane={<section aria-label="Fixture promotion report" />}
          onOpenInGraph={options.onOpenInGraph}
          onExitReferenceFocus={options.onExitReferenceFocus}
          layout={options.layout}
          onLayoutChange={options.onLayoutChange}
        />
      </LocaleContext.Provider>,
    );
  });
  await act(async () => {
    await Promise.resolve();
  });
  return container;
}

/** Click by visible label — the pane has no testids on these controls. */
async function clickByText(host: HTMLElement, text: string) {
  const button = [...host.querySelectorAll("button")].find((el) =>
    (el.textContent ?? "").includes(text),
  );
  if (!button) throw new Error(`button "${text}" not found`);
  await act(async () => {
    button.dispatchEvent(new MouseEvent("click", { bubbles: true }));
  });
  await act(async () => {
    await Promise.resolve();
  });
}

async function typeInEditor(host: HTMLElement, value: string) {
  const textarea = host.querySelector("textarea");
  if (!textarea) throw new Error("draft editor textarea not found");
  await act(async () => {
    const setter = Object.getOwnPropertyDescriptor(
      HTMLTextAreaElement.prototype,
      "value",
    )?.set;
    setter?.call(textarea, value);
    textarea.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

// The idea title is asked in the in-app text prompt (useTextPrompt), which
// portals into document.body.
async function answerIdeaPrompt(value: string) {
  const input = document.body.querySelector<HTMLInputElement>(
    `input[aria-label="${translate("ko", "drafts.idea.prompt")}"]`,
  );
  if (!input?.form) throw new Error("idea title prompt not open");
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await act(async () => {
    input.form!.requestSubmit();
    await Promise.resolve();
  });
}

beforeEach(() => {
  vi.mocked(listDrafts).mockResolvedValue([DRAFT, SECOND_DRAFT]);
  vi.mocked(listScratchpad).mockResolvedValue([]);
  vi.mocked(readDraft).mockResolvedValue(DOC);
  vi.mocked(saveDraft).mockImplementation(async (_w, _id, content) => ({
    ...DOC,
    content: content as string,
    updatedAt: "2026-07-30T01:00:00Z",
  }));
  vi.mocked(setDraftStatus).mockResolvedValue(DRAFT);
  vi.mocked(readScratchpadDocument).mockReset();
  vi.mocked(saveScratchpadDocument).mockReset();
  vi.mocked(transitionScratchpadIdea).mockReset();
  vi.mocked(createScratchpadIdea).mockReset();
  mockIdeationGenerate.mockReset();
  mockPendingIdeaPaths.clear();
  vi.mocked(getDraftsPromoteDefaultDir).mockResolvedValue("_incoming");
});

afterEach(() => {
  act(() => root?.unmount());
  container?.remove();
  root = null;
  container = null;
  vi.clearAllMocks();
  vi.unstubAllGlobals();
});

it("renders an existing promotion report when the Drafts gap tab is selected", async () => {
  const onTabChange = vi.fn();
  const host = await render({ activeTab: "gap", onTabChange });
  expect(host.querySelector('[aria-label="Fixture promotion report"]')).not.toBeNull();
  const ideas = [...host.querySelectorAll<HTMLButtonElement>(".drafts-tabs button")]
    .find((button) => button.textContent === "아이디어·초안");
  expect(ideas?.getAttribute("aria-pressed")).toBe("false");
  await act(async () => ideas?.click());
  expect(onTabChange).toHaveBeenCalledExactlyOnceWith("ideas");
});

describe("DraftsPane unsaved-edit guards", () => {
  // Promotion reads the body from DISK and freezes it as the gap baseline, so an
  // unsaved buffer used to be published as the pre-edit text while the textarea
  // kept showing text that existed nowhere.
  it("flushes the editor before opening the promote dialog", async () => {
    const host = await render();
    await clickByText(host, "예산 검토 준비");
    await clickByText(host, translate("ko", "drafts.detail.edit"));
    await typeInEditor(host, "사용자가 고친 본문");

    await clickByText(host, translate("ko", "drafts.actions.accept"));

    expect(vi.mocked(saveDraft)).toHaveBeenCalledTimes(1);
    expect(vi.mocked(saveDraft).mock.calls[0][2]).toBe("사용자가 고친 본문");
  });

  it("does not promote when the flush fails", async () => {
    vi.mocked(saveDraft).mockRejectedValue(new Error("drafts_conflict"));
    const host = await render();
    await clickByText(host, "예산 검토 준비");
    await clickByText(host, translate("ko", "drafts.detail.edit"));
    await typeInEditor(host, "충돌하는 본문");

    await clickByText(host, translate("ko", "drafts.actions.accept"));

    expect(vi.mocked(saveDraft)).toHaveBeenCalledTimes(1);
    // The promote dialog must not have opened on a body the user never approved.
    expect(host.querySelector("[role=dialog]")).toBeNull();
  });

  it("does not save when the buffer is unchanged", async () => {
    const host = await render();
    await clickByText(host, "예산 검토 준비");
    await clickByText(host, translate("ko", "drafts.detail.edit"));

    await clickByText(host, translate("ko", "drafts.actions.accept"));

    expect(vi.mocked(saveDraft)).not.toHaveBeenCalled();
  });

  it("confirms before replacing a dirty buffer with another draft", async () => {
    const confirm = vi.fn().mockReturnValue(false);
    vi.stubGlobal("confirm", confirm);
    const host = await render();
    await clickByText(host, "예산 검토 준비");
    await clickByText(host, translate("ko", "drafts.detail.edit"));
    await typeInEditor(host, "지키고 싶은 편집");
    vi.mocked(readDraft).mockClear();

    await clickByText(host, "회의 준비");

    expect(confirm).toHaveBeenCalledWith(translate("ko", "drafts.discardEdits"));
    // Declined: the other draft must not be loaded over the buffer.
    expect(vi.mocked(readDraft)).not.toHaveBeenCalled();
  });

  it("ignores an older draft read after a newer selection", async () => {
    let resolveFirst: ((document: DraftDocument) => void) | undefined;
    const firstRead = new Promise<DraftDocument>((resolve) => {
      resolveFirst = resolve;
    });
    const secondDoc = { ...SECOND_DRAFT, content: "두 번째 초안 본문" };
    vi.mocked(readDraft).mockImplementation(async (_work, id) =>
      id === DRAFT.id ? firstRead : secondDoc,
    );
    const host = await render();

    await clickByText(host, DRAFT.title);
    await clickByText(host, SECOND_DRAFT.title);
    resolveFirst?.(DOC);
    await act(async () => {
      await Promise.resolve();
    });

    expect(host.textContent).toContain("두 번째 초안 본문");
    expect(host.textContent).not.toContain("원래 본문");
  });
});

describe("DraftsPane list resize", () => {
  it("restores the saved width and commits keyboard changes", async () => {
    const onLayoutChange = vi.fn();
    const host = await render({
      layout: { draftsListWidth: 420 },
      onLayoutChange,
    });
    const handle = host.querySelector<HTMLElement>('[role="separator"]');
    if (!handle) throw new Error("drafts list resize handle not found");

    expect(handle.getAttribute("aria-label")).toBe(
      translate("ko", "drafts.layout.resizeList"),
    );
    expect(handle.getAttribute("aria-valuemin")).toBe("260");
    expect(handle.getAttribute("aria-valuemax")).toBe("560");
    expect(handle.getAttribute("aria-valuenow")).toBe("420");
    expect(host.querySelector<HTMLElement>(".drafts-pane")?.style.getPropertyValue(
      "--drafts-list-width",
    )).toBe("420px");

    await act(async () => {
      handle.dispatchEvent(
        new KeyboardEvent("keydown", {
          key: "ArrowRight",
          shiftKey: true,
          bubbles: true,
        }),
      );
    });

    expect(handle.getAttribute("aria-valuenow")).toBe("468");
    expect(onLayoutChange).toHaveBeenLastCalledWith({ draftsListWidth: 468 });
    expect(host.querySelector<HTMLElement>(".drafts-pane")?.style.getPropertyValue(
      "--drafts-list-width",
    )).toBe("468px");

    await act(async () => {
      handle.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    });
    expect(handle.getAttribute("aria-valuenow")).toBe("340");
    expect(onLayoutChange).toHaveBeenLastCalledWith({ draftsListWidth: 340 });
  });
});

describe("DraftsPane manual draft creation", () => {
  function dialogRoot(): HTMLElement {
    const dialog = document.body.querySelector<HTMLElement>("[role=dialog]");
    if (!dialog) throw new Error("create dialog not open");
    return dialog;
  }

  async function typeIntoInput(input: Element, value: string) {
    await act(async () => {
      const setter = Object.getOwnPropertyDescriptor(
        HTMLInputElement.prototype,
        "value",
      )?.set;
      setter?.call(input, value);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
  }

  it("creates a manual draft through the dialog and opens it", async () => {
    vi.mocked(createDraft).mockImplementation(async (params) => ({
      ...DRAFT,
      id: "d3",
      kind: params.kind,
      title: params.title,
      status: "new",
      source: params.source,
      importance: params.importance ?? undefined,
    }));
    const host = await render();

    const openButton = [...host.querySelectorAll("button")].find(
      (el) => el.getAttribute("aria-label") === translate("ko", "drafts.create.open"),
    );
    if (!openButton) throw new Error("create button not found");
    await act(async () => {
      openButton.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    });

    const dialog = dialogRoot();
    const titleInput = dialog.querySelector("input:not([type=radio])");
    if (!titleInput) throw new Error("title input not found");
    await typeIntoInput(titleInput, "손으로 쓴 초안");

    const textareas = dialog.querySelectorAll("textarea");
    await act(async () => {
      const setter = Object.getOwnPropertyDescriptor(
        HTMLTextAreaElement.prototype,
        "value",
      )?.set;
      setter?.call(textareas[0], "본문 내용");
      textareas[0].dispatchEvent(new Event("input", { bubbles: true }));
    });

    const submit = [...dialog.querySelectorAll("button")].find(
      (el) => (el.textContent ?? "").trim() === translate("ko", "drafts.create.submit"),
    );
    if (!submit) throw new Error("submit button not found");
    await act(async () => {
      submit.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    });

    expect(vi.mocked(createDraft)).toHaveBeenCalledTimes(1);
    expect(vi.mocked(createDraft).mock.calls[0][0]).toEqual({
      workPath: "/w",
      kind: "task",
      title: "손으로 쓴 초안",
      source: "manual",
      originRefs: [],
      importance: null,
      confidence: null,
      body: "본문 내용",
    });
    // The created draft opens in the detail view (auto new → in-review).
    expect(vi.mocked(readDraft)).toHaveBeenCalledWith("/w", "d3");
    expect(document.body.querySelector("[role=dialog]")).toBeNull();
  });

  it("keeps the submit disabled until a title is entered", async () => {
    const host = await render();
    const openButton = [...host.querySelectorAll("button")].find(
      (el) => el.getAttribute("aria-label") === translate("ko", "drafts.create.open"),
    );
    if (!openButton) throw new Error("create button not found");
    await act(async () => {
      openButton.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    });

    const dialog = dialogRoot();
    const submit = [...dialog.querySelectorAll("button")].find(
      (el) => (el.textContent ?? "").trim() === translate("ko", "drafts.create.submit"),
    );
    if (!submit) throw new Error("submit button not found");
    expect(submit.disabled).toBe(true);

    const titleInput = dialog.querySelector("input:not([type=radio])");
    if (!titleInput) throw new Error("title input not found");
    await typeIntoInput(titleInput, "제목");
    expect(submit.disabled).toBe(false);
  });
});

const IDEA_ENTRY = {
  collection: "ideation" as const,
  relativePath: "seeds/idea.md",
  name: "idea.md",
  source: "manual" as const,
  ideationStage: "seed" as const,
  format: "markdown" as const,
  updatedAt: "2026-07-30T00:00:00Z",
  sizeBytes: 20,
  preview: "Idea body",
  revision: "idea-rev-1",
  stale: false,
  editable: true,
};

const IDEA_DOC = { ...IDEA_ENTRY, content: "# Idea\n\nOriginal body" };

const SECOND_IDEA_ENTRY = {
  ...IDEA_ENTRY,
  relativePath: "seeds/second.md",
  name: "second.md",
  preview: "Second idea body",
};

const SECOND_IDEA_DOC = {
  ...SECOND_IDEA_ENTRY,
  content: "# Second idea\n\nSecond body",
};

const GRAPH_ENTRIES: VaultEntry[] = [
  {
    path: "/w/high.md",
    relPath: "high.md",
    title: "High relation",
    frontmatter: {},
    updatedAt: null,
    wordCount: 1,
    snippet: "",
    fileKind: "md",
    versionCount: 0,
    links: ["hub.md", "low.md"],
  },
  {
    path: "/w/low.md",
    relPath: "low.md",
    title: "Low relation",
    frontmatter: {},
    updatedAt: null,
    wordCount: 1,
    snippet: "",
    fileKind: "md",
    versionCount: 0,
    links: ["high.md"],
  },
  {
    path: "/w/hub.md",
    relPath: "hub.md",
    title: "Hub relation",
    frontmatter: {},
    updatedAt: null,
    wordCount: 1,
    snippet: "",
    fileKind: "md",
    versionCount: 0,
    links: ["high.md", "low.md"],
  },
];

const MANY_GRAPH_ENTRIES: VaultEntry[] = Array.from({ length: 10 }, (_, index) => ({
  ...GRAPH_ENTRIES[0],
  path: `/w/note-${index}.md`,
  relPath: `note-${index}.md`,
  title: `Note ${index}`,
  links: [],
}));

describe("DraftsPane graph relationships", () => {
  it("renders resolved relationship chips from primary workspace entries", async () => {
    vi.mocked(readDraft).mockResolvedValue({
      ...DOC,
      originRefs: ["high.md"],
      promotedTo: "low.md",
      content: "Draft body [[hub]]",
    });
    const onOpenInGraph = vi.fn();
    const host = await render({ entries: GRAPH_ENTRIES, onOpenInGraph });

    await clickByText(host, "예산 검토 준비");

    const relations = host.querySelector('[data-testid="drafts-graph-relations"]');
    expect(relations).not.toBeNull();
    expect(relations?.querySelectorAll(".drafts-related-chip")).toHaveLength(3);
    expect(relations?.textContent).toContain("High relation");
    expect(relations?.textContent).toContain("Low relation");
    expect(relations?.textContent).toContain("Hub relation");

    await clickByText(host, translate("ko", "drafts.openInGraph"));
    expect(onOpenInGraph).toHaveBeenCalledWith({
      docPath: DOC.bodyPath,
      nodePaths: expect.arrayContaining(["high.md", "low.md", "hub.md"]),
    });
  });

  it("does not render relationship chips when entries are absent", async () => {
    vi.mocked(readDraft).mockResolvedValue({
      ...DOC,
      originRefs: ["high.md"],
      promotedTo: "low.md",
      content: "Draft body [[hub]]",
    });
    const host = await render();

    await clickByText(host, "예산 검토 준비");

    expect(host.querySelector('[data-testid="drafts-graph-relations"]')).toBeNull();
  });

  it("caps chips at eight but sends every resolved node to graph focus", async () => {
    const body = MANY_GRAPH_ENTRIES.map((entry) => `[[${entry.relPath.replace(/\.md$/, "")}]]`).join(
      " ",
    );
    vi.mocked(readDraft).mockResolvedValue({ ...DOC, originRefs: [], content: body });
    const onOpenInGraph = vi.fn();
    const host = await render({ entries: MANY_GRAPH_ENTRIES, onOpenInGraph });

    await clickByText(host, "예산 검토 준비");

    const relations = host.querySelector('[data-testid="drafts-graph-relations"]');
    expect(relations?.querySelectorAll(".drafts-related-chip")).toHaveLength(8);
    await clickByText(host, translate("ko", "drafts.openInGraph"));

    expect(onOpenInGraph).toHaveBeenCalledWith({
      docPath: DOC.bodyPath,
      nodePaths: MANY_GRAPH_ENTRIES.map((entry) => entry.relPath),
    });
  });
});

describe("DraftsPane Ideation hub", () => {
  it("edits and saves an idea with its read revision, then transitions its stage", async () => {
    vi.mocked(listScratchpad).mockResolvedValue([IDEA_ENTRY]);
    vi.mocked(readScratchpadDocument).mockResolvedValue(IDEA_DOC);
    vi.mocked(saveScratchpadDocument).mockResolvedValue({
      ...IDEA_DOC,
      content: "Updated body",
      revision: "idea-rev-2",
    });
    vi.mocked(transitionScratchpadIdea).mockResolvedValue({
      ...IDEA_DOC,
      relativePath: "developing/idea.md",
      ideationStage: "developing",
      revision: "idea-rev-3",
      content: "Updated body",
    });
    const host = await render();

    await clickByText(host, "idea.md");
    await clickByText(host, translate("ko", "drafts.detail.edit"));
    await typeInEditor(host, "Updated body");
    await clickByText(host, translate("ko", "drafts.detail.save"));

    expect(vi.mocked(readScratchpadDocument)).toHaveBeenCalledWith(
      "/w",
      "ideation",
      "seeds/idea.md",
    );
    expect(vi.mocked(saveScratchpadDocument)).toHaveBeenCalledWith(
      "/w",
      "ideation",
      "seeds/idea.md",
      "markdown",
      "Updated body",
      "idea-rev-1",
    );

    await clickByText(host, translate("ko", "rightPane.scratchpad.stage.developing"));
    expect(vi.mocked(transitionScratchpadIdea)).toHaveBeenCalledWith(
      "/w",
      "seeds/idea.md",
      "developing",
      "idea-rev-2",
    );
  });

  it("ignores an older idea read after a newer selection", async () => {
    vi.mocked(listScratchpad).mockResolvedValue([IDEA_ENTRY, SECOND_IDEA_ENTRY]);
    let resolveFirst: ((document: typeof IDEA_DOC) => void) | undefined;
    const firstRead = new Promise<typeof IDEA_DOC>((resolve) => {
      resolveFirst = resolve;
    });
    vi.mocked(readScratchpadDocument).mockImplementation(async (_work, _collection, path) =>
      path === IDEA_ENTRY.relativePath ? firstRead : SECOND_IDEA_DOC,
    );
    const host = await render();

    await clickByText(host, IDEA_ENTRY.name);
    await clickByText(host, SECOND_IDEA_ENTRY.name);
    resolveFirst?.(IDEA_DOC);
    await act(async () => {
      await Promise.resolve();
    });

    expect(host.textContent).toContain("Second body");
    expect(host.textContent).not.toContain("Original body");
  });

  it("serializes idea save and stage mutations and disables lifecycle controls", async () => {
    vi.mocked(listScratchpad).mockResolvedValue([IDEA_ENTRY]);
    vi.mocked(readScratchpadDocument).mockResolvedValue(IDEA_DOC);
    let resolveSave: ((document: typeof IDEA_DOC) => void) | undefined;
    const pendingSave = new Promise<typeof IDEA_DOC>((resolve) => {
      resolveSave = resolve;
    });
    vi.mocked(saveScratchpadDocument).mockReturnValue(pendingSave);
    vi.mocked(transitionScratchpadIdea).mockResolvedValue({
      ...IDEA_DOC,
      relativePath: "developing/idea.md",
      ideationStage: "developing",
      revision: "idea-rev-3",
    });
    const host = await render();

    await clickByText(host, IDEA_ENTRY.name);
    await clickByText(host, translate("ko", "drafts.detail.edit"));
    await typeInEditor(host, "Updated while saving");
    await clickByText(host, translate("ko", "drafts.detail.save"));

    const stageButton = [...host.querySelectorAll<HTMLButtonElement>("button")].find((button) =>
      (button.textContent ?? "").includes(
        translate("ko", "rightPane.scratchpad.stage.developing"),
      ),
    );
    if (!stageButton) throw new Error("developing stage button not found");
    expect(stageButton.disabled).toBe(true);
    expect(vi.mocked(transitionScratchpadIdea)).not.toHaveBeenCalled();

    resolveSave?.({ ...IDEA_DOC, content: "Updated while saving", revision: "idea-rev-2" });
    await act(async () => {
      await pendingSave;
      await Promise.resolve();
    });
    await clickByText(host, translate("ko", "rightPane.scratchpad.stage.developing"));
    expect(vi.mocked(transitionScratchpadIdea)).toHaveBeenCalledWith(
      "/w",
      "seeds/idea.md",
      "developing",
      "idea-rev-2",
    );
  });

  it("keeps stage controls locked while implementation generation dispatches", async () => {
    vi.mocked(listScratchpad).mockResolvedValue([IDEA_ENTRY]);
    vi.mocked(readScratchpadDocument).mockResolvedValue(IDEA_DOC);
    let resolveGenerate: (() => void) | undefined;
    const pendingGenerate = new Promise<void>((resolve) => {
      resolveGenerate = resolve;
    });
    mockIdeationGenerate.mockImplementation(async () => {
      await pendingGenerate;
      // The real hook keeps this path pending through mission result ingestion;
      // model that bookkeeping boundary after dispatch resolves.
      mockPendingIdeaPaths.add(IDEA_ENTRY.relativePath);
    });
    vi.mocked(transitionScratchpadIdea).mockResolvedValue({
      ...IDEA_DOC,
      relativePath: "developing/idea.md",
      ideationStage: "developing",
      revision: "idea-rev-2",
    });
    const host = await render();

    await clickByText(host, IDEA_ENTRY.name);
    await clickByText(host, translate("ko", "drafts.idea.generateDraft"));

    const stageButton = [...host.querySelectorAll<HTMLButtonElement>("button")].find((button) =>
      (button.textContent ?? "").includes(
        translate("ko", "rightPane.scratchpad.stage.developing"),
      ),
    );
    if (!stageButton) throw new Error("developing stage button not found");
    expect(stageButton.disabled).toBe(true);
    await clickByText(host, translate("ko", "rightPane.scratchpad.stage.developing"));
    expect(vi.mocked(transitionScratchpadIdea)).not.toHaveBeenCalled();

    resolveGenerate?.();
    await act(async () => {
      await pendingGenerate;
      await Promise.resolve();
    });
    expect(stageButton.disabled).toBe(true);
    await clickByText(host, translate("ko", "rightPane.scratchpad.stage.developing"));
    expect(vi.mocked(transitionScratchpadIdea)).not.toHaveBeenCalled();
  });

  it("guards duplicate new-idea clicks synchronously", async () => {
    vi.mocked(listScratchpad).mockResolvedValue([]);
    let resolveCreate: ((document: typeof IDEA_DOC) => void) | undefined;
    const pendingCreate = new Promise<typeof IDEA_DOC>((resolve) => {
      resolveCreate = resolve;
    });
    vi.mocked(createScratchpadIdea).mockReturnValue(pendingCreate);
    const host = await render();

    const create = host.querySelector<HTMLButtonElement>(
      `[aria-label="${translate("ko", "drafts.idea.create")}"]`,
    );
    if (!create) throw new Error("idea create button not found");
    await act(async () => {
      create.click();
      create.click();
      await Promise.resolve();
    });
    await answerIdeaPrompt("Duplicate click idea");

    expect(vi.mocked(createScratchpadIdea)).toHaveBeenCalledTimes(1);
    expect(create.disabled).toBe(true);

    resolveCreate?.(IDEA_DOC);
    await act(async () => {
      await pendingCreate;
      await Promise.resolve();
    });
    expect(create.disabled).toBe(false);
  });

  it("creates a new idea from the Ideation header and refreshes the list", async () => {
    vi.mocked(listScratchpad).mockResolvedValue([]);
    vi.mocked(createScratchpadIdea).mockResolvedValue(IDEA_DOC);
    const host = await render();

    const create = host.querySelector<HTMLButtonElement>(
      `[aria-label="${translate("ko", "drafts.idea.create")}"]`,
    );
    if (!create) throw new Error("idea create button not found");
    await act(async () => create.click());
    await answerIdeaPrompt("New hub idea");

    expect(vi.mocked(createScratchpadIdea)).toHaveBeenCalledWith("/w", "New hub idea");
    expect(vi.mocked(listScratchpad).mock.calls.length).toBeGreaterThan(1);
  });

  it("creates nothing when the idea title prompt is cancelled", async () => {
    vi.mocked(listScratchpad).mockResolvedValue([]);
    const host = await render();
    const create = host.querySelector<HTMLButtonElement>(
      `[aria-label="${translate("ko", "drafts.idea.create")}"]`,
    );
    if (!create) throw new Error("idea create button not found");
    await act(async () => create.click());

    const cancel = [...document.body.querySelectorAll("form button")].find(
      (button) => button.textContent === translate("ko", "dialog.cancel"),
    );
    if (!cancel) throw new Error("idea title prompt not open");
    await act(async () => {
      cancel.dispatchEvent(new MouseEvent("click", { bubbles: true }));
      await Promise.resolve();
    });

    expect(vi.mocked(createScratchpadIdea)).not.toHaveBeenCalled();
    expect(create.disabled).toBe(false);
  });
});
