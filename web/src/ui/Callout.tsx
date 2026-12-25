import type { ReactNode } from "react";

import { cx, toneSoft, type Tone } from "./tone";

/** A message that needs notice, in the flow of the page. */
export function Callout({
  tone,
  role,
  className,
  children,
}: {
  tone: Extract<Tone, "pos" | "neg" | "warn" | "info">;
  /** `alert` for what just went wrong, `status` for a standing condition. */
  role?: "alert" | "status";
  className?: string;
  children: ReactNode;
}) {
  return (
    <div
      data-callout={tone}
      role={role}
      className={cx(
        "flex flex-col gap-1.5 rounded-md px-3 py-2 wrap-anywhere",
        toneSoft[tone],
        className,
      )}
    >
      {children}
    </div>
  );
}
