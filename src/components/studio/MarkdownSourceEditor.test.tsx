// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { MarkdownSourceEditor } from "./MarkdownSourceEditor";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it("reports no change for a text that only has other line endings", async () => {
  const host = document.createElement("div");
  const root = createRoot(host);
  const onChange = vi.fn();
  const show = (value: string) =>
    act(async () => root.render(<MarkdownSourceEditor value={value} onChange={onChange} />));
  await show("One\r\nTwo\r\n");
  await show("One\nTwo\r\n");
  expect(onChange).not.toHaveBeenCalled();
  expect(host.textContent).toContain("Two");
  await show("One\r\nThree\r\n");
  expect(host.textContent).toContain("Three");
  await act(async () => root.unmount());
});
