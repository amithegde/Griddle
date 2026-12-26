import type { ReactNode } from "react";

import { cx } from "./tone";

export interface Column {
  name: string;
  /** Numbers line up at the right. */
  end?: boolean;
  /** Read out but not shown, for a column of buttons. */
  hidden?: boolean;
}

/** Rows under quiet headings. It scrolls sideways when its panel is narrow. */
export function Table({
  label,
  columns,
  children,
}: {
  label: string;
  columns: Column[];
  children: ReactNode;
}) {
  return (
    <div className="overflow-x-auto">
      <table aria-label={label} className="w-full border-collapse whitespace-nowrap">
        <thead>
          <tr className="text-xs text-muted">
            {columns.map(({ name, end, hidden }) => (
              <th
                key={name}
                scope="col"
                className={cx("px-3 py-1.5 font-medium", end ? "text-right" : "text-left")}
              >
                <span className={cx(hidden && "sr-only")}>{name}</span>
              </th>
            ))}
          </tr>
        </thead>
        <tbody className="[&>tr]:border-t [&>tr]:border-line">{children}</tbody>
      </table>
    </div>
  );
}

export function Cell({
  end = false,
  className,
  title,
  children,
}: {
  end?: boolean;
  className?: string;
  title?: string;
  children: ReactNode;
}) {
  return (
    <td title={title} className={cx("px-3 py-1.5", end && "text-right", className)}>
      {children}
    </td>
  );
}
