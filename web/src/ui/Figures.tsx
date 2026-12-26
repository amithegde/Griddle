import type { ReactNode } from "react";

import { Icon, type IconName } from "./Icon";
import { cx, toneText, type Tone } from "./tone";

export interface Figure {
  name: string;
  value: string;
  tone?: Tone;
  icon?: IconName;
  title?: string;
}

/** Headline numbers in a row that wraps: a quiet label over a large value. */
export function Figures({ figures, dim = false }: { figures: Figure[]; dim?: boolean }) {
  return (
    <dl className="flex flex-wrap gap-x-6 gap-y-2">
      {figures.map(({ name, value, tone, icon, title }) => (
        <div key={name} className="flex min-w-0 flex-auto flex-col gap-0.5">
          <dt className="text-sm whitespace-nowrap text-muted">{name}</dt>
          <dd
            title={title}
            data-tone={tone}
            className={cx(
              "flex items-center gap-1 text-lg font-semibold whitespace-nowrap",
              tone && toneText[tone],
              dim && "opacity-60",
            )}
          >
            {icon && <Icon name={icon} size={12} />}
            {value}
          </dd>
        </div>
      ))}
    </dl>
  );
}

export type Fact = [name: string, value: ReactNode, tone?: Tone];

/** Names and values in two columns, one pair a line. */
export function Facts({ facts, label }: { facts: Fact[]; label?: string }) {
  return (
    <dl aria-label={label} className="flex flex-col gap-1">
      {facts.map(([name, value, tone]) => (
        <div key={name} className="flex justify-between gap-3">
          <dt className="shrink-0 text-secondary">{name}</dt>
          <dd
            data-tone={tone}
            className={cx("min-w-0 text-right wrap-anywhere", tone && toneText[tone])}
          >
            {value}
          </dd>
        </div>
      ))}
    </dl>
  );
}

/** One number of a row, under its name, with what qualifies it below. */
export function Metric({
  name,
  value,
  note,
  tone,
  title,
  className,
}: {
  name: string;
  value: ReactNode;
  note?: ReactNode;
  tone?: Tone;
  title?: string;
  className?: string;
}) {
  return (
    <div title={title} className={cx("flex min-w-0 flex-col items-end text-right", className)}>
      <dt className="text-xs whitespace-nowrap text-muted">{name}</dt>
      <dd
        data-tone={tone}
        className={cx("text-lg font-semibold whitespace-nowrap", tone && toneText[tone])}
      >
        {value}
      </dd>
      {note !== undefined && <dd className="text-xs whitespace-nowrap text-muted">{note}</dd>}
    </div>
  );
}
