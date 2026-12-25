import type { CurveKind } from "../api.gen";
import type { Desk } from "../desk";
import { daysBetween, known, UNKNOWN, valuationTime } from "../format";
import { measureScale, PLAIN, type Scale } from "../measure";
import { Controls, ModeBar, Slider } from "./Controls";
import { PayoffGraph } from "./PayoffGraph";
import { PayoffTable } from "./PayoffTable";

/** The graph or table, its sliders and the mode bar. */
export function Payoff({ desk }: { desk: Desk }) {
  const shown = desk.shown;
  const analysis = shown?.analysis;
  const chosen = measureScale(desk.measure, analysis ?? null);
  const scale = typeof chosen === "string" ? PLAIN : chosen;
  const idle = desk.includedLegs.length === 0;
  const empty = idle
    ? desk.legs.length === 0
      ? "Add a strategy, or a leg from the strikes above or the chain."
      : "Every leg is excluded."
    : (desk.analysisError ??
      (analysis || desk.analysisBusy ? null : `${UNKNOWN}  Payoff unavailable`));
  return (
    <div className="payoff panel">
      <div className={`payoff-view ${desk.health ? "" : "offline"}`}>
        {analysis && !idle ? (
          desk.payoffMode === "table" ? (
            <PayoffTable desk={desk} table={analysis.table} scale={scale} />
          ) : (
            <Graph desk={desk} scale={scale} />
          )
        ) : (
          <div className="empty">{empty ?? "Loading payoff…"}</div>
        )}
      </div>
      <Controls desk={desk} />
      <ModeBar desk={desk} />
    </div>
  );
}

function Graph({ desk, scale }: { desk: Desk; scale: Scale }) {
  const analysis = desk.shown!.analysis;
  const { date, iv } = desk.scenario;
  const usable = (kind: CurveKind) =>
    analysis.curves.find(
      (curve) =>
        curve.kind === kind && curve.points.some((point) => point.profitLossCents !== null),
    );
  const projected = date !== null || iv !== null;
  const curve = (projected ? usable("projected") : undefined) ?? usable("frontExpiry");
  const at = curve?.valuationAt;
  return (
    <>
      {curve ? (
        <PayoffGraph analysis={analysis} points={curve.points} spot={desk.spot} scale={scale} />
      ) : (
        <div className="empty">{UNKNOWN} Payoff unavailable</div>
      )}
      <div className="date">
        <div className="control-head">
          <span className="label">
            DATE:{" "}
            <strong>
              {known(at, (ms) => `${valuationTime(ms)} (${daysBetween(desk.now(), ms)}d)`)}
            </strong>
          </span>
          {curve && (
            <span className={curve.kind === "projected" ? "modeled" : "label"}>
              {curve.kind === "projected" ? "Modeled" : "(At expiration)"}
            </span>
          )}
        </div>
        <Slider
          aria-label="Valuation date"
          min={0}
          max={100}
          step={1}
          value={date ?? 100}
          onChange={(event) => {
            const value = Number(event.target.value);
            desk.setScenario({ date: value === 100 ? null : value });
          }}
          onDoubleClick={() => desk.setScenario({ date: null })}
        />
      </div>
    </>
  );
}
