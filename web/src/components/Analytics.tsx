import { useEffect, useState } from "react";

import { HostError } from "../api";
import { routes, type PositionPriceHistoryResponse, type TrackedPosition } from "../api.gen";
import { LineChart } from "../charts/LineChart";
import type { Desk } from "../desk";
import { known, optionLabel, price, time, title } from "../format";
import { pageHref } from "../pages";
import { Badge } from "../ui/Badge";
import { Callout } from "../ui/Callout";
import { Card, CardHeader, Empty } from "../ui/Card";
import { Field, Select } from "../ui/Field";
import { Facts } from "../ui/Figures";

const message = (error: unknown) => error instanceof HostError ? error.message : "The local host did not respond.";
const axisTime = new Intl.DateTimeFormat("en-US", { month: "short", day: "numeric", hour: "numeric", minute: "2-digit", timeZone: "America/New_York" });
const LIMIT = 200;

export function Analytics({ desk }: { desk: Desk }) {
  const [positions, setPositions] = useState<TrackedPosition[] | null>(null);
  const [error, setError] = useState("");
  const [selected, setSelected] = useState("");
  useEffect(() => {
    let active = true;
    void desk.api.get<TrackedPosition[]>(routes.TRACKED_POSITIONS).then(
      (rows) => { if (active) setPositions(rows); },
      (failure: unknown) => { if (active) setError(message(failure)); },
    );
    return () => { active = false; };
  }, [desk]);
  const position = positions?.find((row) => row.positionId === selected) ?? positions?.[0];
  return <>
    <Card label="Position price history">
      <CardHeader title="Position price history" />
      {error && <Callout tone="warn" role="alert">{error}</Callout>}
      {positions === null && !error && <Empty>Loading positions…</Empty>}
      {positions?.length === 0 && <Empty><a className="text-accent underline" href={pageHref("positions")}>Create or open a position</a></Empty>}
      {position && <div className="max-w-sm px-3 pb-3">
        <Field label="Position"><Select value={position.positionId} onChange={(event) => setSelected(event.target.value)}>
          {positions?.map((row) => <option key={row.positionId} value={row.positionId}>
            {row.name} · {row.symbol} · {title(row.mode)}
          </option>)}
        </Select></Field>
      </div>}
    </Card>
    {position && <History key={position.positionId} desk={desk} position={position} />}
  </>;
}

function History({ desk, position }: { desk: Desk; position: TrackedPosition }) {
  const [history, setHistory] = useState<PositionPriceHistoryResponse | null>(null);
  const [error, setError] = useState("");
  const [chosen, setChosen] = useState("");
  useEffect(() => {
    let active = true;
    void desk.api.get<PositionPriceHistoryResponse>(routes.POSITION_PRICE_HISTORY, {
      positionId: position.positionId, limit: LIMIT,
    }).then(
      (data) => { if (active) setHistory(data); },
      (failure: unknown) => { if (active) setError(message(failure)); },
    );
    return () => { active = false; };
  }, [desk, position.positionId]);
  const samples = history?.samples ?? [];
  const symbols = [...new Set(samples.flatMap((sample) => sample.legs.map((leg) => leg.symbol)))];
  const symbol = symbols.includes(chosen) ? chosen : symbols[0];
  const newest = samples.find((sample) => sample.legs.some((leg) => leg.symbol === symbol));
  const leg = newest?.legs.find((each) => each.symbol === symbol);
  const points = samples.map((sample) => ({
    x: sample.capturedAt, y: sample.legs.find((each) => each.symbol === symbol)?.mark ?? null,
  })).sort((a, b) => a.x - b.x);
  const first = points[0]?.x ?? 0;
  const last = points.at(-1)?.x ?? 0;
  return <Card label="Option mark history">
    <CardHeader title="Option mark history" note={history ? `${samples.length} captures` : undefined}>
      <Badge tone={position.mode === "live" ? "warn" : "info"}>{title(position.mode)}</Badge>
    </CardHeader>
    {error ? <Callout role="alert" tone="warn">{error}</Callout>
      : !history ? <Empty>Loading captured prices…</Empty>
      : !symbol ? <Empty>No option prices have been captured for this position yet.</Empty>
      : <>
        <div className="flex flex-wrap items-end gap-3 px-3 pb-3">
          <Field label="Contract"><Select value={symbol} onChange={(event) => setChosen(event.target.value)}>
            {symbols.map((each) => <option key={each} value={each}>{optionLabel(each)}</option>)}
          </Select></Field>
          {leg && <Facts label="Latest captured quote" facts={[
            ["Mark", known(leg.mark, price)], ["Bid", known(leg.bid, price)], ["Ask", known(leg.ask, price)],
            ["Quote", title(leg.feed)], ["Captured", time(newest?.capturedAt)],
          ]} />}
        </div>
        {points.filter((point) => point.y !== null).length > 1
          ? <div className="h-80 border-t border-line">
            <LineChart label="Captured option marks in points" domain={[first, last]}
              series={[{ name: optionLabel(symbol), color: /P\d{8}$/.test(symbol) ? "put" : "call", points }]}
              formatX={(value) => axisTime.format(value)} formatY={price} />
          </div>
          : <Empty>More captured marks are needed to draw a price trend.</Empty>}
        {history.nextBefore !== null && <p className="px-3 pb-2 text-xs text-muted">Showing the latest {LIMIT} captures.</p>}
      </>}
  </Card>;
}
