import type { ReactNode } from "react";

import { cx, toneSoft, type Tone } from "./tone";

/** A short state in words, colored to match. */
export function Badge({
  tone = "muted",
  solid = false,
  title,
  children,
}: {
  tone?: Tone;
  /** For the one state that must not be missed. */
  solid?: boolean;
  title?: string;
  children: ReactNode;
}) {
  return (
    <span
      data-badge
      data-tone={tone}
      title={title}
      className={cx(
        "inline-flex h-[22px] shrink-0 items-center gap-1 rounded-full px-2.5 text-xs font-semibold whitespace-nowrap",
        solid ? "bg-primary text-on-primary" : toneSoft[tone],
      )}
    >
      {children}
    </span>
  );
}

const BEACONS = {
  pos: "bg-beacon-pos",
  warn: "bg-beacon-warn",
  neg: "bg-beacon-neg",
  muted: "bg-sidebar-muted",
} as const;
export type BeaconTone = keyof typeof BEACONS;

/** A status light. It pulses while things work; words beside it say the state. */
export function Beacon({ tone }: { tone: BeaconTone }) {
  return (
    <span data-beacon={tone} aria-hidden="true" className="relative flex size-2 shrink-0">
      {tone === "pos" && (
        <span className="absolute inset-0 rounded-full bg-beacon-pos opacity-60 motion-safe:animate-ping" />
      )}
      <span className={cx("relative size-2 rounded-full", BEACONS[tone])} />
    </span>
  );
}
