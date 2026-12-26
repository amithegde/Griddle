import type { HTMLAttributes, ReactNode } from "react";

import { cx } from "./tone";

/** A panel. Give it a `label` to make it a named region. */
export function Card({
  label,
  className,
  children,
  ...rest
}: HTMLAttributes<HTMLElement> & { label?: string }) {
  return (
    <section
      {...rest}
      aria-label={label}
      className={cx("min-w-0 border border-line bg-surface", className)}
    >
      {children}
    </section>
  );
}

/** A panel's header, with an optional title and its controls at the right. */
export function CardHeader({
  title,
  note,
  children,
}: {
  title?: ReactNode;
  note?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <div className="flex h-9 shrink-0 items-center gap-2 pr-1.5 pl-3">
      {title != null && <h2 className="shrink-0 font-semibold whitespace-nowrap">{title}</h2>}
      {note !== undefined && <span className="truncate text-sm text-muted">{note}</span>}
      <span className="flex-1" />
      {children}
    </div>
  );
}

/** What a panel says in place of content. */
export function Empty({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <p
      role="status"
      className={cx(
        "flex flex-1 items-center justify-center p-4 text-center text-muted",
        className,
      )}
    >
      {children}
    </p>
  );
}
