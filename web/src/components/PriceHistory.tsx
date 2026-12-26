import { useEffect, useState } from "react";

import { routes, type PositionPriceHistoryResponse } from "../api.gen";
import { LineChart } from "../charts/LineChart";
import type { Desk } from "../desk";
import { known, optionLabel, optionParts, price, time, title } from "../format";
import { Callout } from "../ui/Callout";
import { Empty } from "../ui/Card";
import { Select } from "../ui/Field";
import { Figures } from "../ui/Figures";
import { errorText } from "./useLedger";

const axisTime = new Intl.DateTimeFormat("en-US", { month: "short", day: "numeric", hour: "numeric", minute: "2-digit", timeZone: "America/New_York" });
const LIMIT = 200;

/** The captured marks of one of a position's contracts. Give it a `key` per position. */
export function PriceHistory({ desk, positionId }: { desk: Desk; positionId: string }) {
  const [history, setHistory] = useState<PositionPriceHistoryResponse | null>(null);
  const [error, setError] = useState("");
  const [chosen, setChosen] = useState("");
  useEffect(() => {
    let active = true;
    void desk.api.get<PositionPriceHistoryResponse>(routes.POSITION_PRICE_HISTORY, { positionId, limit: LIMIT }).then(
      (data) => { if (active) setHistory(data); },
      (failure: unknown) => { if (active) setError(errorText(failure)); },
    );
    return () => { active = false; };
  }, [desk, positionId]);
  const samples = history?.samples ?? [];
  const symbols = [...new Set(samples.flatMap((sample) => sample.legs.map((leg) => leg.symbol)))];
  const symbol = symbols.includes(chosen) ? chosen : symbols[0];
  if (error) return <Callout role="alert" tone="warn" className="m-3">{error}</Callout>;
  if (!history) return <Empty>Loading captured prices…</Empty>;
  if (!symbol) return <Empty className="py-10!">No option prices have been captured for this position yet. They are read every three minutes while the market is open.</Empty>;
  const newest = samples.find((sample) => sample.legs.some((leg) => leg.symbol === symbol));
  const leg = newest?.legs.find((each) => each.symbol === symbol);
  const points = samples.map((sample) => ({
    x: sample.capturedAt, y: sample.legs.find((each) => each.symbol === symbol)?.mark ?? null,
  })).sort((a, b) => a.x - b.x);
  return <div className="flex min-h-0 flex-1 flex-col">
    <div className="flex flex-wrap items-center gap-x-8 gap-y-2 px-3 py-2">
      <Select aria-label="Contract" className="max-w-56" value={symbol} onChange={(event) => setChosen(event.target.value)}>
        {symbols.map((each) => <option key={each} value={each}>{optionLabel(each)}</option>)}
      </Select>
      <Figures figures={[
        { name: "Mark", value: known(leg?.mark, price) },
        { name: "Bid", value: known(leg?.bid, price) },
        { name: "Ask", value: known(leg?.ask, price) },
      ]} />
      <span className="ml-auto text-right text-sm text-muted">
        {leg && `${title(leg.feed)} quote · `}{time(newest?.capturedAt)}<br />
        {samples.length} captures{history.nextBefore !== null && `, the latest ${LIMIT}`}
      </span>
    </div>
    {points.filter((point) => point.y !== null).length > 1
      ? <div className="flex h-80 flex-col border-t border-line">
        <LineChart label="Captured option marks in points" domain={[points[0]!.x, points.at(-1)!.x]}
          series={[{ name: optionLabel(symbol), color: optionParts(symbol)?.right ?? "call", points }]}
          formatX={(value) => axisTime.format(value)} formatY={price} />
      </div>
      : <Empty className="border-t border-line py-10!">More captured marks are needed to draw a price trend.</Empty>}
  </div>;
}
