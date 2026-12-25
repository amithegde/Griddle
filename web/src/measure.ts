// Display rescaling of the host's profit and loss. No pricing happens here.
import type { AnalyzeResponse } from "./api.gen";
import { grouped, UNKNOWN } from "./format";

export type Measure = "pl" | "percent" | "value" | "risk";

export const MEASURES: [Measure, string][] = [
  ["pl", "Profit / Loss $"],
  ["percent", "Profit / Loss %"],
  ["value", "Contract Value"],
  ["risk", "% of Max Risk"],
];

/** A host profit or loss in cents shown as `scale * cents + offset`. */
export interface Scale {
  scale: number;
  offset: number;
  unit: "money" | "percent";
}

type Terms = Pick<AnalyzeResponse, "netDebitCents" | "maxLoss">;

/** Profit and loss as the host reports it. */
export const PLAIN: Scale = { scale: 1, offset: 0, unit: "money" };

/** The rescaling, or why the host figures it needs are unusable. */
export function measureScale(measure: Measure, terms: Terms | null): Scale | string {
  if (measure === "pl") return PLAIN;
  if (!terms) return "Waiting for the analysis.";
  if (measure === "risk") {
    const loss = terms.maxLoss;
    if (!loss) return "The maximum loss is unknown.";
    if (loss.kind === "unbounded") return "The maximum loss is unlimited.";
    if (loss.cents === 0) return "There is no amount at risk.";
    return { scale: 100 / Math.abs(loss.cents), offset: 0, unit: "percent" };
  }
  const debit = terms.netDebitCents;
  if (debit === null) return "The net cost is unknown.";
  if (measure === "value") return { scale: 1, offset: debit, unit: "money" };
  if (debit === 0) return "The net cost is zero.";
  return { scale: 100 / Math.abs(debit), offset: 0, unit: "percent" };
}

export const convert = (scale: Scale, cents: number): number => scale.scale * cents + scale.offset;

/** A converted value in a table cell: dollars or percent, without a currency sign. */
export function cellText(scale: Scale, cents: number | null): string {
  if (cents === null) return UNKNOWN;
  const value = convert(scale, cents);
  if (scale.unit === "percent") return `${grouped(value, Math.abs(value) < 10 ? 1 : 0)}%`;
  return grouped(value / 100, 0).replace("−", "-");
}

/** A converted value with its unit, for axes and the chart's hover. */
export function valueText(scale: Scale, value: number, decimals?: number): string {
  if (scale.unit === "percent") return `${grouped(value, decimals ?? 1)}%`;
  const dollars = value / 100;
  const text = grouped(Math.abs(dollars), decimals ?? (Math.abs(dollars) < 100 ? 2 : 0));
  return `${dollars < 0 && /[1-9]/.test(text) ? "−" : ""}$${text}`;
}
