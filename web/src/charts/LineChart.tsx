import { extent } from "d3-array";
import { line } from "d3-shape";

import { AxisX, AxisY, Crosshair, Dot, Frame, MarkX, TipRow } from "./Frame";
import { nearestBy, xScale, yScale, type Plot } from "./scale";
import { SERIES, type SeriesColor } from "./series";

export interface LineSeries {
  name: string;
  color: SeriesColor;
  /** Ascending by `x`. A null `y` is unknown and breaks the line. */
  points: { x: number; y: number | null }[];
}

/** Lines over a shared numeric axis, with every series' value at the pointer. */
export function LineChart({
  label,
  series,
  domain,
  mark,
  formatX,
  formatY,
}: {
  label: string;
  series: LineSeries[];
  domain: [low: number, high: number];
  /** A reference on the x axis. */
  mark?: { x: number; label: string };
  formatX: (value: number, decimals?: number) => string;
  formatY: (value: number, decimals?: number) => string;
}) {
  const xs = [...new Set(series.flatMap((each) => each.points.map((point) => point.x)))].sort(
    (a, b) => a - b,
  );
  const [low = 0, high = 1] = extent(
    series.flatMap((each) => each.points.flatMap((point) => point.y ?? [])),
  );
  const pad = (high - low || Math.abs(high) || 1) * 0.1;
  const scales = (plot: Plot) => ({
    x: xScale(plot, ...domain),
    y: yScale(plot, low - pad, high + pad),
  });
  const at = (plot: Plot, pixel: number) =>
    nearestBy(xs, scales(plot).x.invert(pixel), (value) => value);
  /** The point at `x`, or undefined where the series does not reach. */
  const pointAt = (each: LineSeries, x: number) => each.points.find((point) => point.x === x);
  return (
    <Frame
      label={label}
      draw={(plot, hover) => {
        const { x, y } = scales(plot);
        const path = line<LineSeries["points"][number]>()
          .defined((point) => point.y !== null)
          .x((point) => x(point.x))
          .y((point) => y(point.y!));
        const snapped = hover === null ? undefined : at(plot, hover);
        return (
          <>
            <AxisY plot={plot} scale={y} format={formatY} />
            <AxisX plot={plot} scale={x} format={formatX} />
            {mark && <MarkX plot={plot} x={x(mark.x)} label={mark.label} />}
            {series.map((each) => (
              <path
                key={each.name}
                d={path(each.points) ?? undefined}
                className={SERIES[each.color].stroke}
                fill="none"
                strokeWidth="2"
                strokeLinejoin="round"
                strokeLinecap="round"
              />
            ))}
            {snapped !== undefined && (
              <>
                <Crosshair plot={plot} x={x(snapped)} />
                {series.map((each) => {
                  const value = pointAt(each, snapped)?.y;
                  return (
                    value != null && (
                      <Dot
                        key={each.name}
                        x={x(snapped)}
                        y={y(value)}
                        className={SERIES[each.color].fill}
                      />
                    )
                  );
                })}
              </>
            )}
          </>
        );
      }}
      tip={(plot, pixel) => {
        const x = at(plot, pixel);
        if (x === undefined) return null;
        return (
          <>
            <span className="text-muted">{formatX(x)}</span>
            {series.map((each) => {
              const point = pointAt(each, x);
              return (
                point && (
                  <TipRow
                    key={each.name}
                    mark={SERIES[each.color].bg}
                    value={point.y === null ? "–" : formatY(point.y)}
                    name={each.name}
                  />
                )
              );
            })}
          </>
        );
      }}
    />
  );
}
