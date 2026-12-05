// PathInput: a text input for filesystem paths. While it is not focused it
// scrolls to the end, so a long path shows its tail (the file name) instead of
// a truncated `/Users/...` prefix.

import { useCallback, useLayoutEffect, useRef, type InputHTMLAttributes } from "react";

export function PathInput({ className, onBlur, ...props }: InputHTMLAttributes<HTMLInputElement>) {
  const ref = useRef<HTMLInputElement>(null);
  const showTail = useCallback(() => {
    const node = ref.current;
    if (node && node.ownerDocument.activeElement !== node) {
      node.scrollLeft = node.scrollWidth;
    }
  }, []);
  useLayoutEffect(showTail, [showTail, props.value, props.placeholder]);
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
      onBlur={(event) => {
        onBlur?.(event);
        showTail();
      }}
      {...props}
    />
  );
}
