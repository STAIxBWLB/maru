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

// Find a fitting tail with logarithmically many measurements. Shaping can
// make widths non-monotonic, so the longest fitting tail is not guaranteed.
// If even the last cluster with "..." overflows, let the input clip it.
export function fitTail(
  text: string,
  room: number,
  measure: (value: string) => number,
): string {
  if (!text || measure(text) <= room) return text;
  // Older WebKit can load this module and fall back to code points.
  const clusters = typeof Intl.Segmenter === "function"
    ? Array.from(new Intl.Segmenter(undefined, { granularity: "grapheme" }).segment(text), part => part.segment)
    : Array.from(text);
  const tail = (start: number) => `...${clusters.slice(start).join("")}`;
  let low = 1;
  let high = clusters.length - 1;
  let best = tail(high);
  if (measure(best) > room) return best;
  while (low < high) {
    const mid = (low + high) >> 1;
    const candidate = tail(mid);
    if (measure(candidate) <= room) {
      best = candidate;
      high = mid;
    } else {
      low = mid + 1;
    }
  }
  return best;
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
