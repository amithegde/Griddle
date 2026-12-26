import { cloneElement, useId, type ComponentProps, type ReactElement, type ReactNode } from "react";

import { cx } from "./tone";

/** The look of anything typed into. It fills its row: narrow it with `max-w-*`. */
export const control =
  "h-8 w-full min-w-0 rounded-md border border-line-strong bg-surface px-2.5 text-ink placeholder:text-muted disabled:opacity-50";

export const supportsSecretMask =
  typeof CSS !== "undefined" && CSS.supports?.("-webkit-text-security", "disc") === true;

/** Use CSS masking where supported so the browser treats this as an API key field. */
export const secretInput = {
  autoComplete: "off",
  autoCorrect: "off",
  spellCheck: false,
  type: supportsSecretMask ? "text" : "password",
  className: "secret",
} as const;

export function Input({ className, ...rest }: ComponentProps<"input">) {
  return <input autoComplete="off" {...rest} className={cx(control, className)} />;
}

export function Select({ className, ...rest }: ComponentProps<"select">) {
  return <select {...rest} className={cx(control, "pr-1.5", className)} />;
}

/** A labelled control: above it, or beside it with `inline`. A hint describes it, outside its name. */
export function Field({
  label,
  hint,
  inline = false,
  className,
  children,
}: {
  label: ReactNode;
  hint?: ReactNode;
  inline?: boolean;
  className?: string;
  children: ReactElement<{ "aria-describedby"?: string }>;
}) {
  const hintId = useId();
  return (
    <div className={cx("flex min-w-0 flex-col gap-1", className)}>
      <label
        className={cx(
          "flex min-w-0",
          inline ? "items-center justify-between gap-2" : "flex-col gap-1",
        )}
      >
        <span className="text-sm text-secondary">{label}</span>
        {hint ? cloneElement(children, { "aria-describedby": hintId }) : children}
      </label>
      {hint && (
        <span id={hintId} className="text-xs text-muted">
          {hint}
        </span>
      )}
    </div>
  );
}

export function Checkbox({
  label,
  ...rest
}: Omit<ComponentProps<"input">, "type"> & { label: string }) {
  return (
    <label className="flex items-center gap-2">
      <input {...rest} type="checkbox" className="size-3.5 shrink-0 accent-accent" />
      {label}
    </label>
  );
}
