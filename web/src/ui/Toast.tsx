import type { ReactNode } from "react";

import { IconButton } from "./Button";
import { Icon, type IconName } from "./Icon";
import { cx, toneSoft, type Tone } from "./tone";

export type ToastTone = Extract<Tone, "pos" | "neg" | "warn" | "info">;

// The icon says it too, for those who cannot tell the colors apart.
const LOOKS: Record<ToastTone, { icon: IconName; border: string }> = {
  pos: { icon: "check", border: "border-pos" },
  neg: { icon: "close", border: "border-neg" },
  warn: { icon: "alert", border: "border-warn" },
  info: { icon: "info", border: "border-info" },
};

/** A message under the page's header, at the right, until it is dismissed. */
export function Toast({
  tone,
  children,
  onDismiss,
}: {
  tone: ToastTone;
  children: ReactNode;
  onDismiss: () => void;
}) {
  const { icon, border } = LOOKS[tone];
  return (
    <div
      role="alert"
      data-toast={tone}
      className={cx(
        "fixed top-12 right-4 z-50 max-w-[min(480px,calc(100vw-2rem))] overflow-hidden rounded-md border border-l-4 bg-surface shadow-pop",
        border,
      )}
    >
      <div className={cx("flex items-center gap-2.5 py-2 pr-2 pl-3", toneSoft[tone])}>
        <Icon name={icon} size={16} />
        <span className="font-medium wrap-anywhere text-ink">{children}</span>
        <IconButton icon="close" label="Dismiss" onClick={onDismiss} />
      </div>
    </div>
  );
}
