// Which of the host's curves a payoff graph shows, and what each is called.
import type { AnalyzeResponse, CurveKind, PayoffCurve, PositionView } from "./api.gen";
import type { LaterCurve } from "./charts/PayoffGraph";
import { timeUntil, valuationTime } from "./format";

/** A valuation this much older than the clock stands for the last quotes. */
const NOW_MS = 5 * 60_000;

export interface PayoffCurves {
  /** The curve the graph is about, if any can be drawn. */
  curve: PayoffCurve | undefined;
  name: string;
  later: LaterCurve[];
  /** `curve` is from before the expiration. */
  ahead: boolean;
  /** A date before the expiration can be shown. */
  modeled: boolean;
}

/** `Dec 31 16:00 ET (6d)`, without the days once it is not in the future. */
export const dated = (ms: number, now: number): string =>
  `${valuationTime(ms)}${ms > now ? ` (${timeUntil(now, ms)})` : ""}`;

export function payoffCurves(analysis: AnalyzeResponse, now: number): PayoffCurves {
  const usable = (kind: CurveKind) =>
    analysis.curves.find(
      (curve) =>
        curve.kind === kind && curve.points.some((point) => point.profitLossCents !== null),
    );
  const expiry = usable("frontExpiry");
  const modeled = usable("projected");
  const ahead =
    modeled && !(expiry && modeled.valuationAt >= expiry.valuationAt) ? modeled : undefined;
  const start = analysis.asOf;
  // Legs that expire later are still open then.
  const ending = analysis.estimated ? "First expiration" : "Expiration";
  const name = !ahead
    ? ending
    : ahead.valuationAt !== start
      ? dated(ahead.valuationAt, now)
      : `${now - start > NOW_MS ? "Last quotes" : "Now"}, ${valuationTime(start)}`;
  const next = ahead && usable("later");
  // Minutes before expiry the two can round to one time.
  const between = next && dated(next.valuationAt, now) !== name ? next : undefined;
  return {
    curve: ahead ?? expiry,
    name,
    later: [
      ...(between
        ? [{ curve: between, name: dated(between.valuationAt, now), line: "dashed" as const }]
        : []),
      ...(ahead && expiry
        ? [
            {
              curve: expiry,
              name: `${ending}${expiry.valuationAt > now ? ` (${timeUntil(now, expiry.valuationAt)})` : ""}`,
              line: "dotted" as const,
            },
          ]
        : []),
    ],
    ahead: ahead !== undefined,
    modeled: modeled !== undefined,
  };
}

/** Openings and closings are never drawn as one line: together they are flat. */
export const VIEWS: Record<PositionView, [name: string, does: string]> = {
  current: ["Position now", "The contracts still held, at what every fill cost"],
  combined: ["With new order", "The position once the new order fills"],
  order: ["New order only", "The new order on its own"],
  entry: ["As opened", "Every filled opening and adjustment order together"],
  closing: ["Closing orders", "The filled closing orders on their own"],
};

/** The same, with several new orders. */
export const VIEWS_OF_SEVERAL: typeof VIEWS = {
  ...VIEWS,
  combined: ["With new orders", "The position once all new orders fill"],
  order: ["New orders only", "The new orders together, without the position"],
};
