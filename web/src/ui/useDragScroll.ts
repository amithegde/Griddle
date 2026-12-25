import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type MouseEvent,
  type PointerEvent,
} from "react";

/** Movement that turns a press into a drag. */
export const DRAG_PX = 4;

/**
 * A horizontally scrolling element that also follows a drag and a vertical
 * wheel, and says which ends have more beyond them.
 */
export function useDragScroll<T extends HTMLElement>() {
  const ref = useRef<T>(null);
  const drag = useRef<{ x: number; scroll: number; moved: boolean } | null>(null);
  const [more, setMore] = useState({ left: false, right: false });

  const measure = useCallback(() => {
    const element = ref.current;
    if (!element) return;
    const left = element.scrollLeft > 1;
    const right = element.scrollLeft + element.clientWidth < element.scrollWidth - 1;
    setMore((was) => (was.left === left && was.right === right ? was : { left, right }));
  }, []);
  useEffect(measure);

  // React's wheel listener is passive and could not stop the page scrolling.
  useEffect(() => {
    const element = ref.current;
    if (!element) return;
    const wheel = (event: WheelEvent) => {
      if (Math.abs(event.deltaY) <= Math.abs(event.deltaX)) return;
      const before = element.scrollLeft;
      element.scrollLeft += event.deltaY;
      // At its end the wheel is the page's again.
      if (element.scrollLeft !== before) event.preventDefault();
    };
    element.addEventListener("wheel", wheel, { passive: false });
    window.addEventListener("resize", measure);
    return () => {
      element.removeEventListener("wheel", wheel);
      window.removeEventListener("resize", measure);
    };
  }, [measure]);

  const handlers = {
    onScroll: measure,
    onPointerDown: (event: PointerEvent<T>) => {
      if (event.button !== 0) return;
      const scroll = event.currentTarget.scrollLeft;
      drag.current = { x: event.clientX, scroll, moved: false };
    },
    onPointerMove: (event: PointerEvent<T>) => {
      const current = drag.current;
      if (!current || event.buttons === 0) return;
      const by = event.clientX - current.x;
      if (!current.moved && Math.abs(by) < DRAG_PX) return;
      // Captured only now: a capture from the press would swallow clicks.
      if (!current.moved) event.currentTarget.setPointerCapture?.(event.pointerId);
      current.moved = true;
      event.currentTarget.scrollLeft = current.scroll - by;
    },
    onClickCapture: (event: MouseEvent<T>) => {
      // The click that ends a drag is not a choice.
      if (drag.current?.moved) event.stopPropagation();
      drag.current = null;
    },
  };
  return { ref, more, handlers };
}
