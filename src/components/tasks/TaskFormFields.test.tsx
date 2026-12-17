// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { IpcError } from "../../lib/ipcError";
import { mockTaskMetadata, mockTaskNoteRows } from "../../lib/fixtures";
import { rowToTaskEntry } from "../../lib/tasks";
import { TaskFormFields } from "./TaskFormFields";

vi.mock("../../lib/i18n", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));
vi.mock("../../lib/errorStore", () => ({ setError: vi.fn() }));
vi.mock("../studio/MarkdownSourceEditor", () => ({
  MarkdownSourceEditor: ({ value }: { value: string }) => <textarea value={value} readOnly />,
}));

describe("task form revision", () => {
  let container: HTMLDivElement;
  let root: Root;
  const save = vi.fn();
  const refresh = vi.fn();
  const entry = rowToTaskEntry(mockTaskNoteRows()[0]);
  const metadata = mockTaskMetadata(entry.relPath);

  beforeEach(() => {
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    vi.resetAllMocks();
    container = document.createElement("div");
    root = createRoot(container);
  });
  afterEach(async () => {
    await act(async () => root.unmount());
    vi.unstubAllGlobals();
  });

  async function render(rowRevision: string, detailRevision = rowRevision, bucketTargets?: typeof entry.bucketTargets) {
    await act(async () => {
      root.render(<TaskFormFields entry={{ ...entry, revision: rowRevision, bucketTargets }}
        metadata={{ ...metadata, revision: detailRevision, body: detailRevision }}
        loading={false} onSaveDetails={save} onDirtyChange={() => {}} onRefresh={refresh} />);
    });
    const [reset, submit] = container.querySelectorAll<HTMLButtonElement>(".task-detail-save-actions button");
    return { reset, submit, title: container.querySelector<HTMLInputElement>("input")! };
  }

  async function edit(input: HTMLInputElement, value: string) {
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
  }

  it("refuses to combine schedule fields with a body read at another revision", async () => {
    const { submit, title } = await render("row", "newer-body");
    expect(title.readOnly).toBe(true);
    expect(submit.disabled).toBe(true);
    expect(container.querySelector('[role="alert"]')).not.toBeNull();
    expect(save).not.toHaveBeenCalled();
  });

  it("never rebases a dirty edit when the same path refreshes", async () => {
    const { title } = await render("initial");
    await edit(title, "unsaved");
    const { submit } = await render("new");
    expect(title.value).toBe("unsaved");
    expect(submit.disabled).toBe(true);
    expect(save).not.toHaveBeenCalled();
  });

  it.each([undefined, { archive: "task-2.md" }])(
    "retains the original destination %j until reset even when only collisions change",
    async original => {
      const newer = { archive: "task-3.md" };
      save.mockRejectedValueOnce(new IpcError({ code: "task_conflict", message: "destination changed" }));
      const { title, submit, reset } = await render("same", "same", original);
      const status = container.querySelector<HTMLSelectElement>("select")!;
      await act(async () => {
        status.value = "done";
        status.dispatchEvent(new Event("change", { bubbles: true }));
      });
      await render("same", "same", newer);
      await act(async () => submit.click());
      expect(save).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({ revision: "same", bucketTargets: original }),
        expect.objectContaining({ status: "done" }),
      );
      expect(refresh).toHaveBeenCalledTimes(1);
      expect(submit.disabled).toBe(true);
      await act(async () => reset.click());
      await edit(title, "new edit");
      await act(async () => submit.click());
      expect(save).toHaveBeenLastCalledWith(
        expect.objectContaining({ revision: "same", bucketTargets: newer }),
        expect.objectContaining({ title: "new edit" }),
      );
    },
  );

  it("keeps a rejected draft until reset and requires a new edit against the refreshed revision", async () => {
    save.mockRejectedValueOnce(new IpcError({ code: "task_conflict", message: "changed" }));
    const { title, reset, submit } = await render("old");
    await edit(title, "unsaved");
    await act(async () => submit.click());
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ revision: "old" }),
      expect.objectContaining({ title: "unsaved", body: "old" }));
    expect(refresh).toHaveBeenCalledTimes(1);
    await render("new");
    expect(title.value).toBe("unsaved");
    expect(submit.disabled).toBe(true);
    expect(save).toHaveBeenCalledTimes(1);
    await act(async () => reset.click());
    expect(title.value).toBe(entry.title);
    expect(container.querySelector("textarea")?.value).toBe("new");
    expect(submit.disabled).toBe(true);
    await edit(title, "new edit");
    await act(async () => submit.click());
    expect(save).toHaveBeenLastCalledWith(expect.objectContaining({ revision: "new" }),
      expect.objectContaining({ title: "new edit", body: "new" }));
  });
});
