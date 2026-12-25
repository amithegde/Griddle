import { useId, useRef, useState, type PointerEvent } from "react";

import type { AnalyzeResponse, CurvePoint } from "../api.gen";
import { niceTicks, stepDecimals } from "../chart";
import { PRICE_SCALE } from "../api.gen";
import { grouped, groupedPrice, signed } from "../format";
import { convert, valueText, type Scale } from "../measure";
import { spread } from "../strikes";
import { useSize } from "./useSize";

const LEFT = 62;
const RIGHT = 14;
const TOP = 24;
const BOTTOM = 22;
/** Height over which the line turns from gain to loss. */
const BLEND_PX = 10;

function breakevenSpots(analysis: AnalyzeResponse): number[] {
  return (analysis.breakevens ?? []).flatMap((point) =>
    point.kind === "point"
      ? [point.spot]
      : [point.low, ...(point.high === null ? [] : [point.high])],
  );
}

/** The profit and loss at `at`, between its neighbouring samples. */
function valueAt(points: CurvePoint[], at: number): number | null {
  const after = points.findIndex((point) => point.spot >= at);
  const b = points[after];
  if (!b) return null;
  const a = points[after - 1] ?? b;
  if (a.profitLossCents === null || b.profitLossCents === null) return null;
  const share = b.spot === a.spot ? 0 : (at - a.spot) / (b.spot - a.spot);
  return a.profitLossCents + (b.profitLossCents - a.profitLossCents) * share;
}

export function PayoffGraph({
  analysis,
  points,
  spot,
  scale,
}: {
  analysis: AnalyzeResponse;
  points: CurvePoint[];
  spot: number | null;
  scale: Scale;
}) {
  const box = useRef<HTMLDivElement>(null);
  const { width, height } = useSize(box, 800, 260);
  const [hover, setHover] = useState<number | null>(null);
  const id = useId().replace(/[^a-zA-Z0-9]/g, "");

  const first = points[0]!.spot;
  const xSpan = Math.max(points.at(-1)!.spot - first, 1);
  const values = points.flatMap((point) =>
    point.profitLossCents === null ? [] : [convert(scale, point.profitLossCents)],
  );
  // Where profit and loss is zero, in the measure's units.
  const zeroValue = convert(scale, 0);
  const lowest = Math.min(zeroValue, ...values);
  const highest = Math.max(zeroValue, ...values);
  const pad = (highest - lowest || 1) * 0.08;
  const low = lowest - pad;
  const high = highest + pad;

  const plot = {
    width: Math.max(width - LEFT - RIGHT, 1),
    height: Math.max(height - TOP - BOTTOM, 1),
  };
  const right = LEFT + plot.width;
  const bottom = TOP + plot.height;
  const x = (at: number) => LEFT + (plot.width * (at - first)) / xSpan;
  const y = (value: number) => bottom - (plot.height * (value - low)) / (high - low);
  const zero = y(zeroValue);
  const inside = (at: number) => at >= LEFT - 0.5 && at <= right + 0.5;

  // One path per unbroken run of known values, and the area between it and zero.
  let line = "";
  let area = "";
  let run: string[] = [];
  let from = 0;
  let to = 0;
  const finish = () => {
    if (run.length > 1) {
      line += `M${run.join("L")}`;
      area += `M${from},${zero}L${run.join("L")}L${to},${zero}Z`;
    }
    run = [];
  };
  for (const point of points) {
    if (point.profitLossCents === null) {
      finish();
      continue;
    }
    to = x(point.spot);
    if (run.length === 0) from = to;
    run.push(`${to},${y(convert(scale, point.profitLossCents))}`);
  }
  finish();

  const offset = (at: number) => Math.min(1, Math.max(0, (at - TOP) / plot.height));
  const yTicks = niceTicks(low, high, Math.max(3, Math.floor(plot.height / 30)));
  // Money steps are in cents; labels are in dollars.
  const yDecimals = stepDecimals(scale.unit === "money" ? yTicks.step / 100 : yTicks.step);
  const xTicks = niceTicks(first / PRICE_SCALE, (first + xSpan) / PRICE_SCALE, Math.max(2, Math.floor(plot.width / 68)));
  const xDecimals = stepDecimals(xTicks.step);

  const marks = breakevenSpots(analysis).filter((at) => inside(x(at)));
  const labels = marks.map((at) => ({ center: x(at), width: groupedPrice(at).length * 6.6 + 6 }));
  const lefts = spread(labels, 4, LEFT, right);

  const at = hover === null ? null : first + ((hover - LEFT) / plot.width) * xSpan;
  const cents = at === null ? null : valueAt(points, at);
  const move = (event: PointerEvent<HTMLDivElement>) => {
    const px = event.clientX - event.currentTarget.getBoundingClientRect().left;
    setHover(inside(px) ? px : null);
  };
  const tip =
    at === null
      ? ""
      : `${groupedPrice(at)}${spot ? `  ${signed((at / spot - 1) * 100, 1)}%` : ""}`;
  const tipWidth = tip.length * 6.6 + 14;

  return (
    <div ref={box} className="graph" onPointerMove={move} onPointerLeave={() => setHover(null)}>
      <svg width={width} height={height} role="img" aria-label="Payoff chart">
        <defs>
          <linearGradient id={`line${id}`} gradientUnits="userSpaceOnUse" x1="0" x2="0" y1={TOP} y2={bottom}>
            <stop offset={offset(zero - BLEND_PX / 2)} className="stop-pos" />
            <stop offset={offset(zero + BLEND_PX / 2)} className="stop-neg" />
          </linearGradient>
          <linearGradient id={`area${id}`} gradientUnits="userSpaceOnUse" x1="0" x2="0" y1={TOP} y2={bottom}>
            <stop offset="0" className="stop-pos" stopOpacity="0.55" />
            <stop offset={offset(zero)} className="stop-pos" stopOpacity="0.03" />
            <stop offset={offset(zero)} className="stop-neg" stopOpacity="0.03" />
            <stop offset="1" className="stop-neg" stopOpacity="0.55" />
          </linearGradient>
        </defs>
        {yTicks.values.map((value) => (
          <g key={value}>
            <line className="grid" x1={LEFT} x2={right} y1={y(value)} y2={y(value)} />
            <line className="axis" x1={LEFT - 4} x2={LEFT} y1={y(value)} y2={y(value)} />
            <text className="y-label" x={LEFT - 7} y={y(value) + 4} textAnchor="end">
              {valueText(scale, value, yDecimals)}
            </text>
          </g>
        ))}
        {xTicks.values.map((value) => {
          const px = x(value * PRICE_SCALE);
          return (
            <g key={value}>
              <line className="grid" x1={px} x2={px} y1={TOP} y2={bottom} />
              <line className="axis" x1={px} x2={px} y1={bottom} y2={bottom + 4} />
              {px > LEFT + 18 && px < right - 16 && (
                <text className="x-label" x={px} y={bottom + 16} textAnchor="middle">
                  {grouped(value, xDecimals)}
                </text>
              )}
            </g>
          );
        })}
        <path className="axis" d={`M${LEFT},${TOP}V${bottom}H${right}`} fill="none" />
        <path d={area} fill={`url(#area${id})`} />
        <line className="zero" x1={LEFT} x2={right} y1={zero} y2={zero} />
        <path className="curve" d={line} stroke={`url(#line${id})`} />
        {spot !== null && inside(x(spot)) && (
          <line className="spot-line" x1={x(spot)} x2={x(spot)} y1={TOP} y2={bottom} />
        )}
        {marks.map((mark, index) => (
          <g key={mark} className="breakeven">
            <line x1={x(mark)} x2={x(mark)} y1={TOP - 4} y2={bottom} />
            <text x={lefts[index]! + 3} y={TOP - 9}>
              {groupedPrice(mark)}
            </text>
          </g>
        ))}
        {hover !== null && (
          <g className="crosshair">
            <line x1={hover} x2={hover} y1={TOP} y2={bottom} />
            {cents !== null && (
              <>
                <circle cx={hover} cy={y(convert(scale, cents))} r="4" />
                <rect
                  x={Math.min(hover + 10, right - 90)}
                  y={Math.max(TOP, y(convert(scale, cents)) - 28)}
                  width="90"
                  height="20"
                  rx="4"
                />
                <text
                  className={cents >= 0 ? "gain" : "loss"}
                  x={Math.min(hover + 10, right - 90) + 45}
                  y={Math.max(TOP, y(convert(scale, cents)) - 28) + 14}
                  textAnchor="middle"
                >
                  {valueText(scale, convert(scale, cents))}
                </text>
              </>
            )}
            <rect
              x={Math.max(LEFT, Math.min(hover - tipWidth / 2, right - tipWidth))}
              y="1"
              width={tipWidth}
              height="19"
              rx="4"
            />
            <text
              x={Math.max(LEFT, Math.min(hover - tipWidth / 2, right - tipWidth)) + tipWidth / 2}
              y="15"
              textAnchor="middle"
              xmlSpace="preserve"
            >
              {tip}
            </text>
          </g>
        )}
      </svg>
    </div>
  );
}
