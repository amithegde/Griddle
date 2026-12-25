import { max, min, pairs } from "d3-array";

import { AxisX, AxisY, Frame, MarkX, TipRow } from "./Frame";
import { nearestBy, xScale, yScale, type Plot } from "./scale";
import { SERIES, type SeriesColor } from "./series";

export interface MirrorBar {
  x: number;
  up: number | null;
  down: number | null;
}

const MAX_BAR_PX = 18;

/** A bar with its end away from zero rounded. */
function bar(x: number, width: number, zero: number, end: number): string {
  const r = Math.min(width / 2, 3, Math.abs(end - zero));
  const back = end < zero ? r : -r;
  return `M${x},${zero}V${end + back}Q${x},${end} ${x + r},${end}H${x + width - r}Q${x + width},${end} ${x + width},${end + back}V${zero}Z`;
}

/** Two counts at each place on the axis: one rises from zero, the other hangs. */
export function MirrorBars({
  label,
  bars,
  up,
  down,
  domain,
  mark,
  formatX,
  formatY,
}: {
  label: string;
  /** Ascending by `x`. */
  bars: MirrorBar[];
  up: { name: string; color: SeriesColor };
  down: { name: string; color: SeriesColor };
  domain: [low: number, high: number];
  mark?: { x: number; label: string };
  formatX: (value: number, decimals?: number) => string;
  /** Given sizes, never the sign of a hanging bar. */
  formatY: (value: number) => string;
}) {
  const most = Math.max(max(bars, (each) => each.up ?? 0) ?? 0, 1);
  const least = Math.max(max(bars, (each) => each.down ?? 0) ?? 0, 1);
  const gap = min(pairs(bars), ([a, b]) => b.x - a.x) ?? null;
  const at = (plot: Plot, pixel: number) =>
    nearestBy(bars, xScale(plot, ...domain).invert(pixel), (each) => each.x);
  return (
    <Frame
      label={label}
      draw={(plot, hover) => {
        const x = xScale(plot, ...domain);
        const y = yScale(plot, -least * 1.08, most * 1.08);
        const room = gap === null ? Infinity : x(domain[0] + gap) - x(domain[0]);
        const width = Math.min(MAX_BAR_PX, Math.max(1, room > 6 ? room - 2 : room * 0.7));
        const hovered = hover === null ? undefined : at(plot, hover);
        return (
          <>
            <AxisY plot={plot} scale={y} format={(value) => formatY(Math.abs(value))} />
            <AxisX plot={plot} scale={x} format={formatX} />
            {bars.map((each) => (
              <g
                key={each.x}
                className={hovered && hovered !== each ? "opacity-45" : undefined}
              >
                {!!each.up && (
                  <path
                    d={bar(x(each.x) - width / 2, width, y(0) - 0.5, y(each.up))}
                    className={SERIES[up.color].fill}
                  />
                )}
                {!!each.down && (
                  <path
                    d={bar(x(each.x) - width / 2, width, y(0) + 0.5, y(-each.down))}
                    className={SERIES[down.color].fill}
                  />
                )}
              </g>
            ))}
            <line
              x1={plot.left}
              x2={plot.right}
              y1={y(0)}
              y2={y(0)}
              className="stroke-line-strong"
            />
            {mark && <MarkX plot={plot} x={x(mark.x)} label={mark.label} />}
          </>
        );
      }}
      tip={(plot, pixel) => {
        const found = at(plot, pixel);
        if (!found) return null;
        const row = (side: typeof up, value: number | null) => (
          <TipRow
            mark={SERIES[side.color].bg}
            value={value === null ? "–" : formatY(value)}
            name={side.name}
          />
        );
        return (
          <>
            <span className="text-muted">{formatX(found.x)}</span>
            {row(up, found.up)}
            {row(down, found.down)}
          </>
        );
      }}
    />
  );
}
