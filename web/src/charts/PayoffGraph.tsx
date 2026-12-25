import { extent } from "d3-array";
import { area, line } from "d3-shape";
import { useId } from "react";

import { PRICE_SCALE, type CurvePoint, type PayoffCurve } from "../api.gen";
import { grouped, groupedPrice, signed } from "../format";
import { convert, valueText, type Scale } from "../measure";
import { spread } from "../strikes";
import { AxisX, AxisY, Crosshair, Dot, Frame, LINES, MarkX, TipRow, type LineStyle } from "./Frame";
import { xScale, yScale, type Plot } from "./scale";

/** Height over which the line turns from gain to loss. */
const BLEND_PX = 10;

function breakevenSpots(curve: PayoffCurve): number[] {
  return (curve.breakevens ?? []).flatMap((point) =>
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

/** A curve at a later date than the one the graph is about, for comparison. */
export interface LaterCurve {
  curve: PayoffCurve;
  name: string;
  line: Exclude<LineStyle, "solid">;
}

/**
 * Profit and loss over the underlying's price, green above zero and red below.
 * The fill and the breakevens belong to `curve`.
 */
export function PayoffGraph({
  curve: shown,
  name,
  later = [],
  spot,
  scale,
}: {
  curve: PayoffCurve;
  /** What tells `curve` from the `later` ones. */
  name?: string;
  later?: LaterCurve[];
  spot: number | null;
  scale: Scale;
}) {
  const id = useId().replace(/[^a-zA-Z0-9]/g, "");
  const { points } = shown;
  const first = points[0]!.spot;
  const last = Math.max(points.at(-1)!.spot, first + 1);
  // Where profit and loss is zero, in the measure's units.
  const zeroValue = convert(scale, 0);
  const [lowest = 0, highest = 0] = extent([
    zeroValue,
    ...[points, ...later.map((each) => each.curve.points)].flat().flatMap((point) =>
      point.profitLossCents === null ? [] : [convert(scale, point.profitLossCents)],
    ),
  ]);
  const pad = (highest - lowest || 1) * 0.08;
  // The axis is in dollars, not cents, so that its steps are round.
  const unit = scale.unit === "money" ? 100 : 1;
  const scales = (plot: Plot) => ({
    x: xScale(plot, first / PRICE_SCALE, last / PRICE_SCALE),
    y: yScale(plot, (lowest - pad) / unit, (highest + pad) / unit),
  });
  // The last curve is the most extreme, and it stays put while the date moves.
  const outer = (later.at(-1)?.curve ?? shown).points.map((point) =>
    convert(scale, point.profitLossCents ?? 0),
  );
  const highLeft = outer[0]! - outer.at(-1)! > (highest - lowest) / 4;
  return (
    <Frame
      label="Payoff chart"
      legend={
        name !== undefined && later.length > 0
          ? { keys: [{ name, line: "solid" }, ...later], side: highLeft ? "right" : "left" }
          : undefined
      }
      margin={{ left: 64, top: 26 }}
      draw={(plot, hover) => {
        const { x, y } = scales(plot);
        const px = (price: number) => x(price / PRICE_SCALE);
        const py = (cents: number) => y(convert(scale, cents) / unit);
        const zero = py(0);
        const known = (point: CurvePoint) => point.profitLossCents !== null;
        const curve = line<CurvePoint>()
          .defined(known)
          .x((point) => px(point.spot))
          .y((point) => py(point.profitLossCents!));
        const fill = area<CurvePoint>()
          .defined(known)
          .x((point) => px(point.spot))
          .y0(zero)
          .y1((point) => py(point.profitLossCents!));
        const offset = (at: number) => Math.min(1, Math.max(0, (at - plot.top) / plot.height));
        const gradient = {
          gradientUnits: "userSpaceOnUse",
          x1: 0,
          x2: 0,
          y1: plot.top,
          y2: plot.bottom,
        } as const;
        const marks = breakevenSpots(shown).filter(
          (at) => px(at) >= plot.left - 0.5 && px(at) <= plot.right + 0.5,
        );
        const lefts = spread(
          marks.map((at) => ({ center: px(at), width: groupedPrice(at).length * 6.6 + 6 })),
          4,
          plot.left,
          plot.right,
        );
        const cents = hover === null ? null : valueAt(points, x.invert(hover) * PRICE_SCALE);
        return (
          <>
            <defs>
              <linearGradient id={`line${id}`} {...gradient}>
                <stop offset={offset(zero - BLEND_PX / 2)} className="[stop-color:var(--pos)]" />
                <stop offset={offset(zero + BLEND_PX / 2)} className="[stop-color:var(--neg)]" />
              </linearGradient>
              <linearGradient id={`area${id}`} {...gradient}>
                <stop offset="0" className="[stop-color:var(--pos)]" stopOpacity="0.32" />
                <stop offset={offset(zero)} className="[stop-color:var(--pos)]" stopOpacity="0.03" />
                <stop offset={offset(zero)} className="[stop-color:var(--neg)]" stopOpacity="0.03" />
                <stop offset="1" className="[stop-color:var(--neg)]" stopOpacity="0.32" />
              </linearGradient>
            </defs>
            <AxisY
              plot={plot}
              scale={y}
              format={(value, decimals) => valueText(scale, value * unit, decimals)}
            />
            <AxisX plot={plot} scale={x} format={grouped} grid />
            <path d={fill(points) ?? undefined} fill={`url(#area${id})`} />
            <line x1={plot.left} x2={plot.right} y1={zero} y2={zero} className="stroke-ink/70" />
            {spot !== null && <MarkX plot={plot} x={px(spot)} />}
            {later.map((each) => (
              <path
                key={each.line}
                d={curve(each.curve.points) ?? undefined}
                stroke={`url(#line${id})`}
                fill="none"
                strokeLinejoin="round"
                {...LINES[each.line]}
              />
            ))}
            <path
              d={curve(points) ?? undefined}
              stroke={`url(#line${id})`}
              fill="none"
              strokeLinejoin="round"
              {...LINES.solid}
            />
            {marks.map((mark, index) => (
              <g key={mark}>
                <line
                  x1={px(mark)}
                  x2={px(mark)}
                  y1={plot.top - 4}
                  y2={plot.bottom}
                  className="stroke-info"
                />
                <text
                  x={lefts[index]! + 3}
                  y={plot.top - 10}
                  className="fill-info text-xs font-semibold"
                >
                  {groupedPrice(mark)}
                </text>
              </g>
            ))}
            {hover !== null && <Crosshair plot={plot} x={hover} />}
            {hover !== null && cents !== null && (
              <Dot x={hover} y={py(cents)} className={cents >= 0 ? "fill-pos" : "fill-neg"} />
            )}
          </>
        );
      }}
      tip={(plot, pixel) => {
        const at = scales(plot).x.invert(pixel) * PRICE_SCALE;
        const rows = [
          { name, line: later.length > 0 ? ("solid" as const) : undefined, curve: shown },
          ...later,
        ];
        return (
          <>
            {rows.map((row) => {
              const cents = valueAt(row.curve.points, at);
              return (
                cents !== null && (
                  <TipRow
                    key={row.curve.kind}
                    value={valueText(scale, convert(scale, cents))}
                    name={later.length > 0 ? row.name : undefined}
                    line={row.line}
                    className={cents >= 0 ? "text-pos" : "text-neg"}
                  />
                )
              );
            })}
            <TipRow
              value={groupedPrice(at)}
              name={spot ? `${signed((at / spot - 1) * 100, 1)}%` : undefined}
            />
          </>
        );
      }}
    />
  );
}
