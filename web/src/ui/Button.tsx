import type { AnchorHTMLAttributes, ButtonHTMLAttributes } from "react";

import { Icon, type IconName } from "./Icon";
import { cx } from "./tone";

const VARIANTS = {
  /** The one main action of a view. */
  primary: "bg-primary text-on-primary hover:enabled:bg-primary-hover",
  secondary: "border border-line-strong bg-surface text-ink hover:enabled:bg-hover",
  /** Inside a panel, where a border would be noise. */
  soft: "bg-raised text-ink hover:enabled:bg-hover",
  pos: "bg-pos/12 text-pos hover:enabled:bg-pos/20",
  neg: "bg-neg/12 text-neg hover:enabled:bg-neg/20",
  /** Something is broken and this fixes it. */
  alert: "bg-neg text-surface hover:enabled:bg-neg/85",
} as const;

const SIZES = {
  xs: "h-[22px] min-w-6 px-2 text-sm",
  sm: "h-7 px-3 text-sm",
  lg: "h-9 px-4 text-base",
} as const;

const SHAPE =
  "inline-flex shrink-0 items-center justify-center gap-1.5 rounded-full font-medium whitespace-nowrap transition-colors";

export function Button({
  variant = "secondary",
  size = "sm",
  icon,
  className,
  children,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: keyof typeof VARIANTS;
  size?: keyof typeof SIZES;
  icon?: IconName;
}) {
  return (
    <button
      {...rest}
      className={cx(
        SHAPE,
        "disabled:opacity-40 aria-pressed:bg-selected aria-pressed:text-ink",
        VARIANTS[variant],
        SIZES[size],
        className,
      )}
    >
      {icon && <Icon name={icon} />}
      {children}
    </button>
  );
}

const LINKS = {
  primary: "bg-primary text-on-primary hover:bg-primary-hover",
  secondary: "border border-line-strong bg-surface text-ink hover:bg-hover",
  soft: "bg-raised text-ink hover:bg-hover",
} as const;

/** Goes to another page, looking like a button. */
export function ButtonLink({
  variant = "secondary",
  size = "sm",
  icon,
  className,
  children,
  ...rest
}: AnchorHTMLAttributes<HTMLAnchorElement> & {
  variant?: keyof typeof LINKS;
  size?: keyof typeof SIZES;
  icon?: IconName;
}) {
  return (
    <a {...rest} className={cx(SHAPE, LINKS[variant], SIZES[size], className)}>
      {icon && <Icon name={icon} />}
      {children}
    </a>
  );
}

/** A button that is only an icon. `label` names it and is its tooltip. */
export function IconButton({
  icon,
  label,
  className,
  ...rest
}: Omit<ButtonHTMLAttributes<HTMLButtonElement>, "children" | "aria-label"> & {
  icon: IconName;
  label: string;
}) {
  return (
    <button
      title={label}
      {...rest}
      aria-label={label}
      className={cx(
        "inline-flex size-6 shrink-0 items-center justify-center rounded-md text-secondary transition-colors hover:enabled:bg-hover hover:enabled:text-ink disabled:text-disabled aria-pressed:text-accent",
        className,
      )}
    >
      <Icon name={icon} />
    </button>
  );
}
