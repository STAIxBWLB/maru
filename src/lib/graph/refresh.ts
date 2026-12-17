import { readDocument } from "../api";
import { getEditorTabsState, mapDocTabs } from "../editorTabsStore";
import { setError } from "../errorStore";
import type { ScanOptions } from "../types";
import { rescanWorkspaceEntries } from "../workspaceStore";

// A link may change either endpoint. Only refresh clean tabs which have
// not changed since the read started. Unsaved edits retain their old revision.
export async function refreshGraphDocuments(root: string, options?: ScanOptions): Promise<void> {
  try {
    const entries = await rescanWorkspaceEntries(root, options);
    const byPath = new Map(entries?.map(entry => [entry.path, entry]));
    const tabs = getEditorTabsState().tabs.filter(tab =>
      (tab.workspacePath === root || byPath.has(tab.entry.path)) &&
      tab.document.content === tab.draftContent);
    await Promise.all(tabs.map(async tab => {
      const document = await readDocument(tab.workspacePath, tab.entry.path);
      mapDocTabs(current => current === tab
        ? { ...tab, entry: byPath.get(tab.entry.path) ?? tab.entry, document, draftContent: document.content }
        : current);
    }));
  } catch {
    setError("The link was saved but open documents could not refresh. Reopen the affected notes.");
  }
}
