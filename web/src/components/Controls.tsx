import { useRef } from "react";

import type { Desk } from "../desk";
import { known, UNKNOWN } from "../format";
import { IconButton } from "../ui/Button";
import { Slider } from "../ui/Slider";

const Value = ({ children }: { children: string }) => (
  <strong className="font-semibold text-ink">{children}</strong>
);

/**
 * From now at the left to the earliest expiry at the right. `at` is the
 * valuation date of the curve now shown, `left` its time to expiry, null at
 * expiry, `mixed` whether other legs outlive it, and `unmodeled` whether only the expiry can be shown.
 */
export function DateSlider({
  desk,
  at,
  left,
  mixed,
  unmodeled,
}: {
  desk: Desk;
  at: string;
  left: string | null;
  mixed: boolean;
  unmodeled: boolean;
}) {
  const { date } = desk.scenario;
  return (
    <Slider
      aria-label="Valuation date"
      aria-valuetext={at}
      head={
        <>
          <span className="truncate" title={at}>
            Date <Value>{at}</Value>
          </span>
          {at !== UNKNOWN && (
            <span title={unmodeled ? "An earlier date cannot be modeled" : undefined}>
              {left === null ? `At ${mixed ? "first " : ""}expiration` : `${left} remaining`}
            </span>
          )}
        </>
      }
      min={0}
      max={100}
      step={1}
      value={unmodeled ? 100 : (date ?? 0)}
      disabled={unmodeled || desk.includedLegs.length === 0}
      onChange={(event) => {
        const value = Number(event.target.value);
        desk.setScenario({ date: value === 0 ? null : value });
      }}
      onDoubleClick={() => desk.setScenario({ date: null })}
    />
  );
}

export function RangeSlider({ desk }: { desk: Desk }) {
  const { range } = desk.scenario;
  const shown = range ?? desk.shown?.analysis.rangePercent ?? null;
  return (
    <Slider
      aria-label="Price range"
      head={
        <>
          <span>
            Range <Value>{known(shown, (value) => `±${value.toFixed(1)}%`)}</Value>
          </span>
          <IconButton
            icon="target"
            label="Fit range automatically"
            className="-my-0.5"
            aria-pressed={range === null}
            onClick={() => desk.setScenario({ range: null })}
          />
        </>
      }
      min={0.5}
      max={20}
      step={0.1}
      value={shown ?? 5}
      disabled={desk.spot === null}
      onChange={(event) => desk.setScenario({ range: Number(event.target.value) })}
      onDoubleClick={() => desk.setScenario({ range: null })}
    />
  );
}

export function VolatilitySlider({ desk }: { desk: Desk }) {
  const { iv } = desk.scenario;
  // Only a pointer drag sticks at ×1; arrow keys must be able to leave it.
  const dragging = useRef(false);
  return (
    <Slider
      aria-label="Volatility multiplier"
      head={
        <>
          <span className="truncate">
            Average IV{" "}
            <Value>
              {known(desk.shown?.analysis.averageIvBps, (bps) => `${(bps / 100).toFixed(1)}%`)}
            </Value>
          </span>
          <span className={iv === null ? undefined : "font-semibold text-info"}>
            ×{(iv ?? 1).toFixed(2)}
          </span>
        </>
      }
      min={0.1}
      max={3}
      step={0.05}
      value={iv ?? 1}
      disabled={desk.includedLegs.length === 0}
      onPointerDown={() => (dragging.current = true)}
      onPointerUp={() => (dragging.current = false)}
      onPointerCancel={() => (dragging.current = false)}
      onChange={(event) => {
        let value = Math.round(Number(event.target.value) * 100) / 100;
        if (dragging.current && Math.abs(value - 1) < 0.08) value = 1;
        desk.setScenario({ iv: value === 1 ? null : value });
      }}
      onDoubleClick={() => desk.setScenario({ iv: null })}
    />
  );
}
