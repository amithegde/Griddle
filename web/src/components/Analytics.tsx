import { useEffect, useState } from "react";

import { routes, type TrackedPosition } from "../api.gen";
import type { Desk } from "../desk";
import { gain, known, symbolName, title } from "../format";
import { modeTone, stateTones, terminalPosition } from "../orders";
import { pageHref, positionHref } from "../pages";
import { Badge } from "../ui/Badge";
import { ButtonLink } from "../ui/Button";
import { Callout } from "../ui/Callout";
import { Card, CardHeader, Empty } from "../ui/Card";
import { cx, toneText } from "../ui/tone";
import { PositionPayoff } from "./PositionPayoff";
import { PriceHistory } from "./PriceHistory";
import { errorText } from "./useLedger";

const READ_MS = 15_000;

/** What holds contracts first, and what has ended last. */
const rank = (position: TrackedPosition): number =>
  terminalPosition(position) ? 2 : position.contracts?.length ? 0 : 1;

/** A position's payoff and its captured prices, beside the list to choose it from. */
export function Analytics({ desk }: { desk: Desk }) {
  const [positions, setPositions] = useState<TrackedPosition[] | null>(null);
  const [error, setError] = useState("");
  const [selected, setSelected] = useState("");
  useEffect(() => {
    let active = true;
    let reading = false;
    const read = async () => {
      if (reading) return;
      reading = true;
      try {
        const rows = await desk.api.get<TrackedPosition[]>(routes.TRACKED_POSITIONS);
        if (!active) return;
        setPositions(rows.sort((a, b) => rank(a) - rank(b)));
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
  }, [desk]);
  const position = positions?.find((row) => row.positionId === selected) ?? positions?.[0];
  return <>
    {error && <Callout tone="warn" role="alert">{error}{positions && " What is shown may be old."}</Callout>}
    {positions === null && !error && <Card><Empty>Loading positions…</Empty></Card>}
    {positions?.length === 0 && <Card label="Position analytics">
      <Empty className="flex-col gap-3 py-16!">
        Payoffs and captured prices appear here for each position.
        <ButtonLink href={pageHref("positions")}>Create or open a position</ButtonLink>
      </Empty>
    </Card>}
    {position && <div className="grid items-start gap-gutter @4xl:grid-cols-[280px_minmax(0,1fr)]">
      <Card label="Positions" className="flex max-h-72 flex-col @4xl:sticky @4xl:top-0 @4xl:max-h-[calc(100cqh-var(--spacing-gutter))]">
        <CardHeader title="Positions" note={positions?.length} />
        <ul className="min-h-0 overflow-y-auto [scrollbar-width:thin]">
          {positions?.map((row) => {
            const profit = row.summary.profitLossCents;
            return <li key={row.positionId} className="border-t border-line">
              <button type="button" aria-pressed={row === position} onClick={() => setSelected(row.positionId)}
                className="flex w-full items-center gap-2 px-3 py-2 text-left hover:bg-hover focus-visible:-outline-offset-2 aria-pressed:bg-selected">
                <span className="min-w-0 flex-1">
                  <span className="block truncate font-medium">{row.name}</span>
                  <span className="block text-xs text-muted">{symbolName(row.symbol)} · {title(row.mode)} · {title(row.state)}</span>
                </span>
                <span className={cx("font-semibold", profit !== null && toneText[profit < 0 ? "neg" : "pos"])}>{known(profit, gain)}</span>
              </button>
            </li>;
          })}
        </ul>
      </Card>
      <div className="flex min-w-0 flex-col gap-gutter">
        <Card label="Payoff" className="flex flex-col">
          <CardHeader title={position.name} note={`${symbolName(position.symbol)} payoff`}>
            <Badge tone={modeTone(position.mode)}>{title(position.mode)}</Badge>
            <Badge tone={stateTones[position.state]}>{title(position.state)}</Badge>
            <ButtonLink variant="soft" href={positionHref(position.positionId)}>Open position</ButtonLink>
          </CardHeader>
          <div className="flex min-h-60 flex-col border-t border-line"><PositionPayoff key={position.positionId} desk={desk} position={position} /></div>
        </Card>
        <Card label="Position price history" className="flex min-h-60 flex-col">
          <CardHeader title="Position price history" note="Captured option marks" />
          <PriceHistory key={position.positionId} desk={desk} positionId={position.positionId} />
        </Card>
      </div>
    </div>}
  </>;
}
