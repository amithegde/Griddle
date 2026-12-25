import { useEffect, useState, type RefObject } from "react";

/** The rendered size of an element, with a fallback before it is measured. */
export function useSize(ref: RefObject<Element | null>, width: number, height: number) {
  const [size, setSize] = useState({ width, height });
  useEffect(() => {
    const element = ref.current;
    if (!element || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(([entry]) => {
      if (entry) {
        setSize({ width: entry.contentRect.width, height: entry.contentRect.height });
      }
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, [ref]);
  return size;
}
