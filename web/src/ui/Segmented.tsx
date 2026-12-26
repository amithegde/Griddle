import { Icon, type IconName } from "./Icon";
import { cx } from "./tone";

export interface Option<T extends string> {
  value: T;
  name: string;
  icon?: IconName;
  /** What it stands for, when the name is short. */
  title?: string;
  /** Why it cannot be chosen. */
  disabled?: string;
}

/** One choice of a few, all visible. */
export function Segmented<T extends string>({
  label,
  options,
  value,
  onChange,
  grow = false,
}: {
  label: string;
  options: Option<T>[];
  value: T;
  onChange: (value: T) => void;
  /** Fill the row, sharing its width. */
  grow?: boolean;
}) {
  return (
    <div
      role="group"
      aria-label={label}
      className={cx("flex min-w-0 gap-0.5 rounded-full bg-raised p-0.5", grow && "flex-1")}
    >
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          aria-pressed={option.value === value}
          disabled={option.disabled !== undefined}
          title={option.disabled ?? option.title}
          onClick={() => onChange(option.value)}
          className={cx(
            "inline-flex h-6 min-w-0 items-center justify-center gap-1.5 truncate rounded-full border border-transparent px-3 text-sm font-medium text-secondary transition-colors hover:enabled:text-ink disabled:text-disabled aria-pressed:border-line-strong aria-pressed:bg-surface aria-pressed:text-ink",
            grow && "flex-1",
          )}
        >
          {option.icon && <Icon name={option.icon} />}
          {option.name}
        </button>
      ))}
    </div>
  );
}
