import {
  useEffect,
  useLayoutEffect,
  useRef,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";

/** Where a menu hangs from, in viewport pixels. */
export interface Anchor {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

const MARGIN = 8;
const GAP = 4;

/** Below the anchor, above it when there is no room, and always on screen. */
export function menuPosition(
  anchor: Anchor,
  size: { width: number; height: number },
  view: { width: number; height: number },
): { left: number; top: number } {
  const center = (anchor.left + anchor.right) / 2;
  const clamp = (value: number, limit: number) =>
    Math.max(MARGIN, Math.min(value, limit - MARGIN));
  const below = anchor.bottom + GAP;
  const above = anchor.top - GAP - size.height;
  const fitsBelow = below + size.height <= view.height - MARGIN;
  return {
    left: clamp(center - size.width / 2, view.width - size.width),
    top: clamp(fitsBelow || above < MARGIN ? below : above, view.height - size.height),
  };
}

const items = (menu: HTMLElement) =>
  [...menu.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].filter(
    (item) => !item.disabled,
  );

export function Menu({
  anchor,
  label,
  onClose,
  children,
}: {
  anchor: Anchor;
  label: string;
  /** `press` is the outside press that closed it, if one did. */
  onClose: (press?: Event) => void;
  children: ReactNode;
}) {
  const menu = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  useLayoutEffect(() => {
    close.current = onClose;
  });

  useLayoutEffect(() => {
    const element = menu.current;
    if (!element) return;
    const { left, top } = menuPosition(
      anchor,
      { width: element.offsetWidth, height: element.offsetHeight },
      { width: window.innerWidth, height: window.innerHeight },
    );
    element.style.left = `${left}px`;
    element.style.top = `${top}px`;
  });

  useEffect(() => {
    const opener = document.activeElement;
    const element = menu.current;
    if (element) items(element)[0]?.focus();
    return () => {
      // Focus goes back unless the user has already put it elsewhere.
      const active = document.activeElement;
      const lost = !active || active === document.body || element?.contains(active);
      if (lost && opener instanceof HTMLElement && opener.isConnected) {
        opener.focus({ preventScroll: true });
      }
    };
  }, []);

  useEffect(() => {
    const outside = (target: EventTarget | null) =>
      !(target instanceof Node && menu.current?.contains(target));
    const press = (event: Event) => {
      if (outside(event.target)) close.current(event);
    };
    const moved = (event: Event) => {
      if (outside(event.target)) close.current();
    };
    const escape = (event: globalThis.KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.stopPropagation();
      event.preventDefault();
      close.current();
    };
    window.addEventListener("pointerdown", press, true);
    window.addEventListener("keydown", escape, true);
    window.addEventListener("scroll", moved, true);
    window.addEventListener("resize", moved);
    return () => {
      window.removeEventListener("pointerdown", press, true);
      window.removeEventListener("keydown", escape, true);
      window.removeEventListener("scroll", moved, true);
      window.removeEventListener("resize", moved);
    };
  }, []);

  const keydown = (event: KeyboardEvent<HTMLDivElement>) => {
    // Keys typed in a menu are not workspace shortcuts.
    event.stopPropagation();
    const enabled = items(event.currentTarget);
    const at = enabled.indexOf(document.activeElement as HTMLButtonElement);
    const count = enabled.length;
    const next =
      event.key === "ArrowDown" || event.key === "ArrowRight"
        ? (at + 1) % count
        : event.key === "ArrowUp" || event.key === "ArrowLeft"
          ? (at <= 0 ? count : at) - 1
          : event.key === "Home"
            ? 0
            : event.key === "End"
              ? count - 1
              : null;
    if (event.key === "Tab") {
      event.preventDefault();
      close.current();
    } else if (next !== null) {
      event.preventDefault();
      enabled[next]?.focus();
    }
  };

  return createPortal(
    <div ref={menu} className="menu" role="menu" aria-label={label} onKeyDown={keydown}>
      {children}
    </div>,
    document.body,
  );
}
