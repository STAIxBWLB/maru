// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { RichMarkdownEditor } from "./RichMarkdownEditor";

// BlockNote needs a real browser; these tests are about the text that it gets and gives.
const { editor, view } = vi.hoisted(() => ({
  editor: {
    document: [],
    tryParseMarkdownToBlocks: vi.fn(async (_markdown: string) => []),
    replaceBlocks: vi.fn(),
    blocksToMarkdownLossy: vi.fn(async () => "New\n"),
  },
  view: { change: () => {} },
}));
vi.mock("@blocknote/react", async (original) => ({
  ...(await original<typeof import("@blocknote/react")>()),
  useCreateBlockNote: () => editor,
}));
vi.mock("@blocknote/mantine", () => ({
  BlockNoteView: ({ onChange }: { onChange: () => void }) => {
    view.change = onChange;
    return null;
  },
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const value = "---\nHeading\n---\nBody\n";
let root: Root;

beforeEach(() => {
  vi.clearAllMocks();
  root = createRoot(document.createElement("div"));
});
afterEach(async () => act(async () => root.unmount()));

it.each([
  ["shows a note without its header and puts the header back", false, "Body\n", "---\nHeading\n---\nNew\n"],
  ["shows and gives back the whole of a text", true, value, "New\n"],
] as const)("%s", async (_name, textOnly, shown, given) => {
  const onChange = vi.fn();
  await act(async () => root.render(<RichMarkdownEditor value={value} textOnly={textOnly} onChange={onChange} />));
  expect(editor.tryParseMarkdownToBlocks).toHaveBeenLastCalledWith(shown);
  await act(async () => view.change());
  expect(onChange).toHaveBeenLastCalledWith(given);
});
