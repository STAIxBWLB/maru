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

// Longest tail of `text` (cut on a grapheme cluster, prefixed "...") that fits
// `room`. Cutting inside a cluster (a ZWJ emoji, a combining mark) breaks its
// shaping and can make the tail wider, so clusters are never split; between
// clusters width shrinks as the cut moves right, so binary search.
// Older WebViews lack Intl.Segmenter; fall back to code points there (a ZWJ
// sequence may then be cut, but the tail still fits).
const segmenter = typeof Intl.Segmenter === "function" ? new Intl.Segmenter() : null;

function clusters(text: string): string[] {
  return segmenter
    ? Array.from(segmenter.segment(text), (part) => part.segment)
    : Array.from(text);
}

export function fitTail(
  text: string,
  room: number,
  measure: (value: string) => number,
): string {
  if (measure(text) <= room) return text;
  const points = clusters(text);
  if (points.length < 2) return text;
  const tail = (start: number) => `...${points.slice(start).join("")}`;
  let low = 1;
  let high = points.length - 1;
  let best = -1;
  while (low <= high) {
    const mid = (low + high) >> 1;
    if (measure(tail(mid)) <= room) {
      best = mid;
      high = mid - 1;
    } else {
      low = mid + 1;
    }
  }
  // Nothing fits: the shortest tail, so the prefix is never what shows.
  return tail(best < 0 ? points.length - 1 : best);
}

let measureContext: CanvasRenderingContext2D | null | undefined;

function tailFit(node: HTMLInputElement, text: string): string {
  const style = getComputedStyle(node);
  const room =
    node.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
  // No layout (hidden or jsdom): nothing to fit yet.
  if (!(room > 0)) return text;
  if (measureContext === undefined) {
    measureContext = node.ownerDocument.createElement("canvas").getContext("2d");
  }
  const context = measureContext;
  if (!context) return text;
  context.font = `${style.fontStyle} ${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
  return fitTail(text, room, (value) => context.measureText(value).width);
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
