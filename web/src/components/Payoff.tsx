import type { CurveKind } from "../api.gen";
import { PayoffGraph, type LaterCurve } from "../charts/PayoffGraph";
import type { Desk } from "../desk";
import { timeUntil, UNKNOWN, valuationTime } from "../format";
import { MEASURES, measureScale, PLAIN } from "../measure";
import { Card, CardHeader, Empty } from "../ui/Card";
import { Segmented } from "../ui/Segmented";
import { cx } from "../ui/tone";
import { DateSlider, RangeSlider, VolatilitySlider } from "./Controls";
import { PayoffTable } from "./PayoffTable";

/** A valuation this much older than the clock stands for the last quotes. */
const NOW_MS = 5 * 60_000;

/** The graph or table of profit and loss, its views above and its what-ifs below. */
export function Payoff({ desk }: { desk: Desk }) {
  const analysis = desk.shown?.analysis;
  const terms = analysis ?? null;
  const chosen = measureScale(desk.measure, terms);
  const scale = typeof chosen === "string" ? PLAIN : chosen;
  const idle = desk.includedLegs.length === 0;
  const graph = desk.payoffMode === "graph";

  const usable = (kind: CurveKind) =>
    analysis?.curves.find(
      (curve) =>
        curve.kind === kind && curve.points.some((point) => point.profitLossCents !== null),
    );
  const expiry = usable("frontExpiry");
  const modeled = usable("projected");
  const ahead =
    modeled && !(expiry && modeled.valuationAt >= expiry.valuationAt) ? modeled : undefined;
  const curve = idle ? undefined : (ahead ?? expiry);
  const now = desk.now();
  // `Dec 31 16:00 ET (6d)`, without the days once it is not in the future.
  const dated = (ms: number) =>
    `${valuationTime(ms)}${ms > now ? ` (${timeUntil(now, ms)})` : ""}`;
  const start = analysis?.asOf ?? null;
  // Legs that expire later are still open then.
  const ending = analysis?.estimated ? "First expiration" : "Expiration";
  const name = !ahead
    ? ending
    : ahead.valuationAt !== start
      ? dated(ahead.valuationAt)
      : `${now - start > NOW_MS ? "Last quotes" : "Now"}, ${valuationTime(start)}`;
  const next = ahead && usable("later");
  // Minutes before expiry the two can round to one time.
  const between = next && dated(next.valuationAt) !== name ? next : undefined;
  const later: LaterCurve[] = [
    ...(between
      ? [{ curve: between, name: dated(between.valuationAt), line: "dashed" as const }]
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
  ];
  const empty = idle
    ? desk.legs.length === 0
      ? "Add a strategy, or a leg from the strikes below or the chain."
      : "Every leg is excluded."
    : (desk.analysisError ??
      (analysis || desk.analysisBusy ? null : `${UNKNOWN}  Payoff unavailable`));

  return (
    <Card label="Payoff" className="flex min-h-0 flex-1 flex-col overflow-hidden">
      <CardHeader title="Payoff">
        <Segmented
          label="Measure"
          value={typeof chosen === "string" ? "pl" : desk.measure}
          onChange={(measure) => desk.setMeasure(measure)}
          options={MEASURES.map(([value, label]) => {
            const each = measureScale(value, terms);
            return { value, name: label, disabled: typeof each === "string" ? each : undefined };
          })}
        />
        <Segmented
          label="Payoff view"
          value={desk.payoffMode}
          onChange={(mode) => desk.setPayoffMode(mode)}
          options={[
            { value: "graph", name: "Graph", icon: "graph" },
            { value: "table", name: "Table", icon: "table" },
          ]}
        />
      </CardHeader>
      <div className={cx("flex min-h-0 flex-1 flex-col", !desk.health && "opacity-65")}>
        {!analysis || idle ? (
          <Empty>{empty ?? "Loading payoff…"}</Empty>
        ) : !graph ? (
          <PayoffTable desk={desk} table={analysis.table} scale={scale} />
        ) : curve ? (
          <PayoffGraph curve={curve} name={name} later={later} spot={desk.spot} scale={scale} />
        ) : (
          <Empty>{UNKNOWN} Payoff unavailable</Empty>
        )}
      </div>
      <div
        className={cx(
          "grid shrink-0 gap-6 border-t border-line px-3 py-1",
          graph ? "grid-cols-[1.4fr_1fr_1fr]" : "grid-cols-2",
        )}
      >
        {graph && (
          <DateSlider
            desk={desk}
            at={!curve ? UNKNOWN : ahead ? name : dated(curve.valuationAt)}
            left={
              ahead && analysis?.frontExpiryAt
                ? timeUntil(ahead.valuationAt, analysis.frontExpiryAt)
                : null
            }
            mixed={analysis?.estimated ?? false}
            unmodeled={curve !== undefined && !modeled}
          />
        )}
        <RangeSlider desk={desk} />
        <VolatilitySlider desk={desk} />
      </div>
    </Card>
  );
}
