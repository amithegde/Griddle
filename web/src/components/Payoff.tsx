import { PayoffGraph } from "../charts/PayoffGraph";
import type { Desk } from "../desk";
import { gain, timeUntil, UNKNOWN } from "../format";
import { MEASURES, measureScale, PLAIN } from "../measure";
import { dated, payoffCurves, VIEWS, VIEWS_OF_SEVERAL } from "../payoff";
import { Card, CardHeader, Empty } from "../ui/Card";
import { Icon } from "../ui/Icon";
import { Segmented } from "../ui/Segmented";
import { cx, toneText } from "../ui/tone";
import { DateSlider, RangeSlider, VolatilitySlider } from "./Controls";
import { PayoffTable } from "./PayoffTable";

/** Which payoff of the position shows, and what the host leaves out of it. */
function Views({ desk }: { desk: Desk }) {
  const valuation = desk.valuation;
  if (!valuation || valuation.view === null) return null;
  const closed = valuation.closedProfitLossCents;
  const several = desk.placed.length > 1;
  const names = several ? VIEWS_OF_SEVERAL : VIEWS;
  return (
    <div className="flex min-h-9 shrink-0 flex-wrap items-center gap-x-3 gap-y-1 border-t border-line px-1.5 py-1">
      <Segmented
        label="Payoff of"
        value={valuation.view}
        onChange={(view) => desk.setPositionView(view)}
        options={valuation.views.map((value) => ({
          value,
          name: names[value][0],
          title: names[value][1],
        }))}
      />
      {closed !== null && (
        <span className="text-sm">
          {several ? "The new orders close" : "The new order closes"} the position for{" "}
          <strong className={cx("font-semibold", toneText[closed < 0 ? "neg" : "pos"])}>
            {gain(closed)}
          </strong>
          .
        </span>
      )}
      {valuation.warnings.map((warning) => (
        <span key={warning} className="flex items-center gap-1 text-sm text-warn">
          <Icon name="alert" size={12} />
          {warning}.
        </span>
      ))}
    </div>
  );
}

/** The graph or table of profit and loss, its views above and its what-ifs below. */
export function Payoff({ desk }: { desk: Desk }) {
  const analysis = desk.shown?.analysis;
  const terms = analysis ?? null;
  const chosen = measureScale(desk.measure, terms);
  const scale = typeof chosen === "string" ? PLAIN : chosen;
  const idle = !desk.charting;
  const graph = desk.payoffMode === "graph";
  const now = desk.now();
  const curves = analysis && !idle ? payoffCurves(analysis, now) : undefined;
  const curve = curves?.curve;
  const empty = idle
    ? desk.allLegs.length === 0
      ? "Add a strategy, or a leg from the strike line or the chain."
      : "Every leg is excluded."
    : (desk.shownError ??
      (analysis || desk.analysisWaiting ? null : `${UNKNOWN}  Payoff unavailable`));

  return (
    <Card label="Payoff" className="flex min-h-0 flex-1 flex-col overflow-hidden">
      <CardHeader>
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
      <Views desk={desk} />
      <div className={cx("flex min-h-0 flex-1 flex-col", !desk.health && "opacity-65")}>
        {!analysis || idle ? (
          <Empty>{empty ?? "Loading payoff…"}</Empty>
        ) : !graph ? (
          <PayoffTable desk={desk} table={analysis.table} scale={scale} />
        ) : curves && curve ? (
          <PayoffGraph
            curve={curve}
            name={curves.name}
            later={curves.later}
            spot={desk.spot}
            scale={scale}
          />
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
            at={!curves || !curve ? UNKNOWN : curves.ahead ? curves.name : dated(curve.valuationAt, now)}
            left={
              curve && curves?.ahead && analysis?.frontExpiryAt
                ? timeUntil(curve.valuationAt, analysis.frontExpiryAt)
                : null
            }
            mixed={analysis?.estimated ?? false}
            unmodeled={curve !== undefined && !curves?.modeled}
          />
        )}
        <RangeSlider desk={desk} />
        <VolatilitySlider desk={desk} />
      </div>
    </Card>
  );
}
