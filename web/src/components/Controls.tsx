import { useRef, type CSSProperties, type InputHTMLAttributes } from "react";

import type { Desk, PayoffMode } from "../desk";
import { known } from "../format";
import { MEASURES, measureScale } from "../measure";
import { Icon } from "./Icons";

/** A range input with its filled part painted. */
export function Slider(
  props: InputHTMLAttributes<HTMLInputElement> & { min: number; max: number; value: number },
) {
  const { min, max, value } = props;
  const fill = Math.min(100, Math.max(0, ((value - min) / (max - min)) * 100));
  return <input {...props} type="range" className="slider" style={{ "--fill": `${fill}%` } as CSSProperties} />;
}

export const IV_MIN = 0.1;
export const IV_MAX = 3;
const ivAt = (multiplier: number) => `${((multiplier - IV_MIN) / (IV_MAX - IV_MIN)) * 100}%`;

export function Controls({ desk }: { desk: Desk }) {
  const { range, iv } = desk.scenario;
  const analysis = desk.shown?.analysis;
  const shownRange = range ?? analysis?.rangePercent ?? null;
  const idle = desk.includedLegs.length === 0;
  // Only a pointer drag sticks at ×1; arrow keys must be able to leave it.
  const dragging = useRef(false);
  return (
    <div className="controls panel-part">
      <div className="control">
        <div className="control-head">
          <span className="label">
            RANGE <strong>{known(shownRange, (value) => `±${value.toFixed(1)}%`)}</strong>
          </span>
          <button
            className="icon-button"
            aria-label="Fit range automatically"
            title="Fit range automatically"
            aria-pressed={range === null}
            onClick={() => desk.setScenario({ range: null })}
          >
            <Icon name="target" />
          </button>
        </div>
        <Slider
          aria-label="Price range"
          min={0.5}
          max={20}
          step={0.1}
          value={shownRange ?? 5}
          disabled={desk.spot === null}
          onChange={(event) => desk.setScenario({ range: Number(event.target.value) })}
          onDoubleClick={() => desk.setScenario({ range: null })}
        />
      </div>
      <div className="control">
        <div className="control-head">
          <span className="label">
            AVERAGE IMPLIED VOLATILITY{" "}
            <strong>{known(analysis?.averageIvBps, (bps) => `${(bps / 100).toFixed(1)}%`)}</strong>
          </span>
          {iv !== null && <span className="modeled">×{iv.toFixed(2)}</span>}
        </div>
        <Slider
          aria-label="Volatility multiplier"
          min={IV_MIN}
          max={IV_MAX}
          step={0.05}
          value={iv ?? 1}
          disabled={idle}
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
        <div className="ticks-under" aria-hidden="true">
          {[1, 2, 3].map((tick) => (
            <span key={tick} style={{ left: ivAt(tick) }}>
              ×{tick}
            </span>
          ))}
        </div>
      </div>
    </div>
  );
}

const MODES: [PayoffMode, string][] = [
  ["table", "Table"],
  ["graph", "Graph"],
];

export function ModeBar({ desk }: { desk: Desk }) {
  const terms = desk.shown?.analysis ?? null;
  const chosen = typeof measureScale(desk.measure, terms) === "string" ? "pl" : desk.measure;
  return (
    <div className="mode-bar panel-part">
      <div className="segmented" role="group" aria-label="Payoff view">
        {MODES.map(([mode, name]) => (
          <button
            key={mode}
            className="segment"
            aria-pressed={desk.payoffMode === mode}
            onClick={() => desk.setPayoffMode(mode)}
          >
            <Icon name={mode} />
            {name}
          </button>
        ))}
      </div>
      <div className="segmented grow" role="group" aria-label="Measure">
        {MEASURES.map(([measure, name]) => {
          const scale = measureScale(measure, terms);
          const why = typeof scale === "string" ? scale : undefined;
          return (
            <button
              key={measure}
              className="segment"
              aria-pressed={chosen === measure}
              disabled={why !== undefined}
              title={why}
              onClick={() => desk.setMeasure(measure)}
            >
              {name}
            </button>
          );
        })}
      </div>
    </div>
  );
}
