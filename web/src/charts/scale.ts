// Scales, ticks and series lookups shared by the charts. D3 does the math and
// React draws.
import { bisector, tickStep } from "d3-array";
import { scaleLinear, type ScaleLinear } from "d3-scale";

export type Scale = ScaleLinear<number, number>;

/** The drawing area inside a chart's margins, in pixels. */
export interface Plot {
  left: number;
  right: number;
  top: number;
  bottom: number;
  width: number;
  height: number;
}

export function plotArea(
  size: { width: number; height: number },
  margin: { left: number; right: number; top: number; bottom: number },
): Plot {
  const width = Math.max(size.width - margin.left - margin.right, 1);
  const height = Math.max(size.height - margin.top - margin.bottom, 1);
  const { left, top } = margin;
  return { left, top, width, height, right: left + width, bottom: top + height };
}

export const xScale = (plot: Plot, low: number, high: number): Scale =>
  scaleLinear([low, high], [plot.left, plot.right]);

export const yScale = (plot: Plot, low: number, high: number): Scale =>
  scaleLinear([low, high], [plot.bottom, plot.top]);

/** Round values about `spacing` pixels apart, and the decimals that tell them apart. */
export function axisTicks(scale: Scale, spacing: number): { values: number[]; decimals: number } {
  const [from = 0, to = 0] = scale.range();
  const [low = 0, high = 0] = scale.domain();
  const count = Math.max(2, Math.floor(Math.abs(to - from) / spacing));
  if (!(high > low)) return { values: [low], decimals: 0 };
  return { values: scale.ticks(count), decimals: stepDecimals(tickStep(low, high, count)) };
}

export const stepDecimals = (step: number): number =>
  step >= 1 || step <= 0 ? 0 : Math.min(Math.ceil(-Math.log10(step) - 1e-9), 4);

/** The item whose `x` is nearest `at`; `items` ascend by `x`. */
export const nearestBy = <T,>(items: T[], at: number, x: (item: T) => number): T | undefined =>
  items[bisector(x).center(items, at)];
