import { useEffect, useState } from "react";

import {
  routes,
  type AnalyzePositionRequest,
  type AnalyzePositionResponse,
  type PositionView,
  type QuotesResponse,
  type TrackedPosition,
} from "../api.gen";
import { PayoffGraph } from "../charts/PayoffGraph";
import type { Desk } from "../desk";
import { PLAIN } from "../measure";
import { payoffCurves, VIEWS } from "../payoff";
import { Callout } from "../ui/Callout";
import { Empty } from "../ui/Card";
import { Figures } from "../ui/Figures";
import { cx } from "../ui/tone";
import { summary } from "./Stats";
import { errorText } from "./useLedger";

const READ_MS = 15_000;
/** Without a draft there are only these. Opening and closing orders get one each. */
const SHOWN = ["current", "entry", "closing"] as const satisfies PositionView[];

/** A position's payoffs: what it holds, what was opened, and what the closing orders did. */
export function PositionPayoff({ desk, position }: { desk: Desk; position: TrackedPosition }) {
  const [payoffs, setPayoffs] = useState<AnalyzePositionResponse[] | null>(null);
  const [spot, setSpot] = useState<number | null>(null);
  const [error, setError] = useState("");
  const { positionId, symbol } = position;
  useEffect(() => {
    let active = true;
    let reading = false;
    const analyze = (view: PositionView | null) => {
      const request: AnalyzePositionRequest = {
        positionId, view, draft: null, ivMultiplier: null, datePercent: 0, rangePercent: null, table: null,
      };
      return desk.api.post<AnalyzePositionResponse>(routes.ANALYZE_POSITION, request);
    };
    const read = async () => {
      if (reading) return;
      reading = true;
      try {
        const [first, quotes] = await Promise.all([
          analyze(null),
          desk.api.get<QuotesResponse>(routes.QUOTES, { symbols: symbol }).catch(() => null),
        ]);
        const views = SHOWN.filter((view) => first.views.includes(view));
        const answers = await Promise.all(views.map((view) => (view === first.view ? first : analyze(view))));
        if (!active) return;
        setPayoffs(answers);
        setSpot(quotes?.quotes[0]?.price ?? null);
        setError("");
      } catch (failure) {
        if (active) setError(errorText(failure));
      } finally {
        reading = false;
      }
    };
    void read();
    const timer = window.setInterval(() => void read(), READ_MS);
    return () => { active = false; window.clearInterval(timer); };
  }, [desk, positionId, symbol]);

  if (!payoffs) {
    return error ? <Callout tone="warn" role="alert" className="m-3">{error}</Callout> : <Empty>Loading payoff…</Empty>;
  }
  if (payoffs.length === 0) return <Empty className="py-10!">The payoff appears once an order fills.</Empty>;
  const now = desk.now();
  return <>
    {error && <Callout tone="warn" role="alert" className="m-3">{error} What is shown may be old.</Callout>}
    <div className={cx("grid gap-px bg-line",
      payoffs.length > 1 && "@5xl:grid-cols-2",
      payoffs.length > 2 && "@5xl:*:first:col-span-2 @[100rem]:grid-cols-3 @[100rem]:*:first:col-span-1")}>
      {payoffs.map(({ view, analysis, warnings }) => {
        if (!view) return null;
        const [name, does] = VIEWS[view];
        const curves = analysis && payoffCurves(analysis, now);
        return <section key={view} aria-label={name} className="flex min-w-0 flex-col bg-surface">
          <div className="flex flex-col gap-2 px-3 py-2">
            <p><strong className="font-semibold">{name}</strong> <span className="text-sm text-muted">{does}</span></p>
            <Figures figures={summary(analysis ?? undefined)} />
          </div>
          <div className="flex h-72 flex-col border-t border-line">
            {curves?.curve
              ? <PayoffGraph curve={curves.curve} name={curves.name} later={curves.later} spot={spot} scale={PLAIN} />
              : <Empty>This payoff cannot be drawn.</Empty>}
          </div>
          {warnings.map((warning) => <p key={warning} className="border-t border-line px-3 py-1 text-xs text-warn">{warning}.</p>)}
        </section>;
      })}
    </div>
  </>;
}
