import type { ReactNode } from "react";

import { cx } from "./tone";

export interface Tab<T extends string> {
  value: T;
  name: string;
  /** Beside the name, such as how many there are. */
  note?: ReactNode;
}

const TAB =
  "relative inline-flex h-9 shrink-0 items-center gap-1.5 px-3 font-medium transition-colors";
const CHOSEN =
  "text-ink after:absolute after:inset-x-2 after:bottom-0 after:h-0.5 after:rounded-full after:bg-accent";
const OTHER = "text-secondary hover:text-ink";
const ROW = "flex min-w-0 overflow-x-auto scrollbar-none";

/** What a panel shows, along its top. */
export function Tabs<T extends string>({
  label,
  tabs,
  value,
  onChange,
}: {
  label: string;
  tabs: Tab<T>[];
  value: T;
  onChange: (value: T) => void;
}) {
  return (
    <div role="group" aria-label={label} className={ROW}>
      {tabs.map((tab) => (
        <button
          key={tab.value}
          type="button"
          aria-pressed={tab.value === value}
          onClick={() => onChange(tab.value)}
          className={cx(TAB, tab.value === value ? CHOSEN : OTHER)}
        >
          {tab.name}
          {tab.note !== undefined && (
            <span className="rounded-full bg-raised px-1.5 text-xs text-muted">{tab.note}</span>
          )}
        </button>
      ))}
    </div>
  );
}

/** Tabs that are addresses of their own, so reload and Back keep them. */
export function TabLinks<T extends string>({
  label,
  tabs,
  value,
  href,
}: {
  label: string;
  tabs: Tab<T>[];
  value: T;
  href: (value: T) => string;
}) {
  return (
    <nav aria-label={label} className={ROW}>
      {tabs.map((tab) => (
        <a
          key={tab.value}
          href={href(tab.value)}
          aria-current={tab.value === value ? "page" : undefined}
          className={cx(TAB, tab.value === value ? CHOSEN : OTHER)}
        >
          {tab.name}
        </a>
      ))}
    </nav>
  );
}
