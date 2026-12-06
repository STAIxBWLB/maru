// PathInput: a text input for filesystem paths. While it is not focused it
// scrolls to the end, so a long path shows its tail (the file name) instead of
// a truncated `/Users/...` prefix. A placeholder (an inherited path) cannot
// scroll, so one that does not fit is cut from the front with "...".

import {
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
  type InputHTMLAttributes,
} from "react";

function tailFit(node: HTMLInputElement, text: string): string {
  const style = getComputedStyle(node);
  const room =
    node.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
  // No layout (hidden or jsdom): nothing to fit yet.
  if (!(room > 0)) return text;
  const context = node.ownerDocument.createElement("canvas").getContext("2d");
  if (!context) return text;
  context.font = `${style.fontStyle} ${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
  if (context.measureText(text).width <= room) return text;
  for (let start = 1; start < text.length; start += 1) {
    const candidate = `...${text.slice(start)}`;
    if (context.measureText(candidate).width <= room) return candidate;
  }
  return text;
}

export function PathInput({
  className,
  onBlur,
  placeholder,
  title,
  ...props
}: InputHTMLAttributes<HTMLInputElement>) {
  const ref = useRef<HTMLInputElement>(null);
  const [shownPlaceholder, setShownPlaceholder] = useState(placeholder);
  const showTail = useCallback(() => {
    const node = ref.current;
    if (!node) return;
    setShownPlaceholder(placeholder ? tailFit(node, placeholder) : placeholder);
    if (node.ownerDocument.activeElement !== node) {
      node.scrollLeft = node.scrollWidth;
    }
  }, [placeholder]);
  useLayoutEffect(showTail, [showTail, props.value]);
  useLayoutEffect(() => {
    const node = ref.current;
    if (!node || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(showTail);
    observer.observe(node);
    return () => observer.disconnect();
  }, [showTail]);
  return (
    <input
      ref={ref}
      className={className ? `path-input ${className}` : "path-input"}
      placeholder={shownPlaceholder}
      title={title ?? (!props.value && shownPlaceholder !== placeholder ? placeholder : undefined)}
      onBlur={(event) => {
        onBlur?.(event);
        showTail();
      }}
      {...props}
    />
  );
}
