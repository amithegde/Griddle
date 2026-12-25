import { useRef, useState } from "react";

import type { CurveKind, CurvePoint } from "../api.gen";
import type { Desk } from "../desk";
import { known, pnl, price, signed, time, UNKNOWN } from "../format";
import { useSize } from "./useSize";

export function Payoff({ desk }: { desk: Desk }) {
  const { date, range, iv } = desk.scenario;
  const kind: CurveKind = date !== null || iv !== null ? "projected" : "frontExpiry";
  const curve = desk.analysis?.curves.find(
    (candidate) =>
      candidate.kind === kind && candidate.points.some((point) => point.profitLossCents !== null),
  );
  const valuation = time(curve?.valuationAt, "day");
  const idle = desk.legs.length === 0;
  return (
    <div className={`payoff ${desk.health ? "" : "offline"}`}>
      {curve ? (
        <Curve desk={desk} points={curve.points} />
      ) : (
        <div className="empty">
          {idle
            ? "Add a leg from the chain."
            : (desk.analysisError ??
              (desk.analysisBusy ? "Loading payoff…" : `${UNKNOWN}  Payoff unavailable`))}
        </div>
      )}
      <div className="sliders">
        <label>
          <span className="label">DATE</span>
          <input
            type="range"
            aria-label="Valuation date"
            min={0}
            max={100}
            step={1}
            value={date ?? 100}
            disabled={idle}
            onChange={(event) => {
              const value = Number(event.target.value);
              desk.setScenario({ date: value === 100 ? null : value });
            }}
            onDoubleClick={() => desk.setScenario({ date: null })}
          />
          <span className="date-value">
            {valuation}
            {(date ?? 100) === 100 && valuation !== UNKNOWN ? " · at expiry" : ""}
          </span>
        </label>
        <div>
          <label>
            <span className="label">RANGE</span>
            <input
              type="range"
              aria-label="Price range"
              min={0.5}
              max={20}
              step={0.1}
              value={range ?? 5}
              disabled={desk.spot === null}
              onChange={(event) => desk.setScenario({ range: Number(event.target.value) })}
              onDoubleClick={() => desk.setScenario({ range: null })}
            />
            <span className="range-value">
              {range === null ? "Auto" : `±${range.toFixed(1)}%`}
            </span>
          </label>
          <label>
            <span className="label">IV</span>
            <input
              type="range"
              aria-label="Volatility multiplier"
              min={0.5}
              max={2}
              step={0.05}
              value={iv ?? 1}
              disabled={idle}
              onChange={(event) => {
                const value = Number(event.target.value);
                desk.setScenario({ iv: value === 1 ? null : value });
              }}
              onDoubleClick={() => desk.setScenario({ iv: null })}
            />
            <span className="iv-value">
              {known(desk.analysis?.averageIvBps, (bps) => `${(bps / 100).toFixed(1)}%`)} (×
              {(iv ?? 1).toFixed(2)})
            </span>
          </label>
          {kind === "projected" && <span className="badge info">MODELED</span>}
          <button className="button" onClick={() => desk.resetScenario()}>
            Reset
          </button>
        </div>
      </div>
    </div>
  );
}

function Curve({ desk, points }: { desk: Desk; points: CurvePoint[] }) {
  const svg = useRef<SVGSVGElement>(null);
  const size = useSize(svg, 800, 260);
  const [hover, setHover] = useState<number | null>(null);
  const first = points[0]!;
  const last = points.at(-1)!;
  const values = points.flatMap((point) => point.profitLossCents ?? []);
  const min = Math.min(0, ...values);
  const span = Math.max(Math.max(0, ...values) - min, 1);

  const plot = {
    left: 68,
    top: 22,
    width: Math.max(size.width - 92, 1),
    height: Math.max(size.height - 52, 1),
  };
  const right = plot.left + plot.width;
  const bottom = plot.top + plot.height;
  const xSpan = Math.max(last.spot - first.spot, 1);
  const yLow = min - span * 0.1;
  const x = (spot: number) => plot.left + (plot.width * (spot - first.spot)) / xSpan;
  const y = (value: number) => bottom - (plot.height * (value - yLow)) / (span * 1.2);
  const zero = y(0);
  const inside = (at: number) => at >= plot.left && at <= right;

  const areas = { pos: "", neg: "" };
  const lines = { pos: "", neg: "" };
  const segment = (ax: number, ay: number, bx: number, by: number) => {
    const tone = ay < zero || by < zero ? "pos" : "neg";
    lines[tone] += `M${ax},${ay}L${bx},${by}`;
    areas[tone] += `M${ax},${zero}L${ax},${ay}L${bx},${by}L${bx},${zero}Z`;
  };
  for (let index = 1; index < points.length; index += 1) {
    const a = points[index - 1]!;
    const b = points[index]!;
    if (a.profitLossCents === null || b.profitLossCents === null) continue;
    const [ax, ay, bx, by] = [x(a.spot), y(a.profitLossCents), x(b.spot), y(b.profitLossCents)];
    if ((ay - zero) * (by - zero) < 0) {
      const crossing = ax + (bx - ax) * ((zero - ay) / (by - ay));
      segment(ax, ay, crossing, zero);
      segment(crossing, zero, bx, by);
    } else {
      segment(ax, ay, bx, by);
    }
  }

  const thresholds = (desk.analysis?.breakevens ?? []).flatMap((point) =>
    point.kind === "point" ? [point.spot] : [point.low, ...(point.high === null ? [] : [point.high])],
  );

  const sample =
    hover === null
      ? undefined
      : points
          .filter((point) => point.profitLossCents !== null)
          .reduce<CurvePoint | undefined>(
            (best, point) =>
              !best || Math.abs(x(point.spot) - hover) < Math.abs(x(best.spot) - hover)
                ? point
                : best,
            undefined,
          );
  const spot = desk.spot;

  return (
    <svg
      ref={svg}
      className="curve"
      role="img"
      aria-label="Payoff chart"
      onPointerMove={(event) => {
        const box = event.currentTarget.getBoundingClientRect();
        const at = event.clientX - box.left;
        setHover(inside(at) ? at : null);
      }}
      onPointerLeave={() => setHover(null)}
    >
      <defs>
        <linearGradient id="gain" gradientUnits="userSpaceOnUse" x1="0" x2="0" y1={plot.top} y2={zero}>
          <stop offset="0" className="gain-vivid" />
          <stop offset="1" className="gain-faint" />
        </linearGradient>
        <linearGradient id="loss" gradientUnits="userSpaceOnUse" x1="0" x2="0" y1={zero} y2={bottom}>
          <stop offset="0" className="loss-faint" />
          <stop offset="1" className="loss-vivid" />
        </linearGradient>
      </defs>
      {[0, 0.25, 0.5, 0.75, 1].map((fraction) => {
        const gx = plot.left + plot.width * fraction;
        const amount = yLow + span * 1.2 * fraction;
        return (
          <g key={fraction}>
            <line className="grid" x1={gx} x2={gx} y1={plot.top} y2={bottom} />
            <line className="grid" x1={plot.left} x2={right} y1={y(amount)} y2={y(amount)} />
            <text className="axis-text" x={5} y={y(amount) + 4}>
              {pnl(Math.round(amount))}
            </text>
            <text className="axis-text" x={gx - 20} y={bottom + 19}>
              {price(first.spot + xSpan * fraction)}
            </text>
          </g>
        );
      })}
      <line className="zero" x1={plot.left} x2={right} y1={zero} y2={zero} />
      {spot !== null && inside(x(spot)) && (
        <line className="spot-line" x1={x(spot)} x2={x(spot)} y1={plot.top} y2={bottom} />
      )}
      {thresholds
        .filter((threshold) => inside(x(threshold)))
        .map((threshold) => (
          <g key={threshold} className="breakeven">
            <line x1={x(threshold)} x2={x(threshold)} y1={plot.top} y2={bottom} />
            <text x={x(threshold) + 3} y={plot.top + 10}>
              {price(threshold)}
            </text>
          </g>
        ))}
      <path d={areas.pos} fill="url(#gain)" />
      <path d={areas.neg} fill="url(#loss)" />
      <path d={lines.pos} className="curve-gain" />
      <path d={lines.neg} className="curve-loss" />
      {sample && sample.profitLossCents !== null && (
        <g className="crosshair">
          <line x1={x(sample.spot)} x2={x(sample.spot)} y1={plot.top} y2={bottom} />
          <line x1={plot.left} x2={right} y1={y(sample.profitLossCents)} y2={y(sample.profitLossCents)} />
          <rect x={Math.min(x(sample.spot) + 10, right - 190)} y={plot.top + 15} width={190} height={24} />
          <text x={Math.min(x(sample.spot) + 10, right - 190) + 8} y={plot.top + 31}>
            {price(sample.spot)}
            {spot ? `  ${signed((sample.spot / spot - 1) * 100, 1)}%` : ""}
            {"  "}
            {pnl(sample.profitLossCents)}
          </text>
        </g>
      )}
    </svg>
  );
}
