import { useEffect, useState, type ReactNode } from "react";

import { IconButton } from "./Button";
import { cx } from "./tone";

const WIDTHS = {
  sm: "max-w-[420px]",
  lg: "max-w-[980px]",
} as const;

/**
 * A dialog over the page. A press outside it closes it. The app makes the page
 * behind it inert and closes it on Escape. Focus returns to where it was.
 */
export function Modal({
  title,
  width = "sm",
  onClose,
  header = true,
  children,
  footer,
}: {
  title: string;
  width?: keyof typeof WIDTHS;
  onClose: () => void;
  /** Its title and close button. Off when the content has its own. */
  header?: boolean;
  children: ReactNode;
  footer?: ReactNode;
}) {
  // Read while rendering: by the first effect a field inside has the focus.
  const [opener] = useState(() => document.activeElement);
  useEffect(
    () => () => {
      if (opener instanceof HTMLElement && opener.isConnected) {
        opener.focus({ preventScroll: true });
      }
    },
    [opener],
  );
  return (
    <div
      className="fixed inset-0 z-30 flex items-center justify-center bg-scrim p-4"
      onPointerDown={(event) => event.target === event.currentTarget && onClose()}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={title}
        className={cx(
          "flex max-h-full w-full flex-col overflow-hidden rounded-lg border border-line-strong bg-surface shadow-pop",
          WIDTHS[width],
        )}
      >
        {header && (
          <header className="flex h-12 shrink-0 items-center justify-between border-b border-line pr-3 pl-4">
            <h1 className="text-lg font-semibold">{title}</h1>
            <IconButton icon="close" label="Close" onClick={onClose} />
          </header>
        )}
        {children}
        {footer && (
          <footer className="flex shrink-0 items-center justify-end gap-2 border-t border-line px-4 py-3">
            {footer}
          </footer>
        )}
      </div>
    </div>
  );
}
