import type { RefObject } from "react";

import type { FeedStatus } from "../api.gen";
import type { Desk } from "../desk";
import { groupedPrice, known, signed, symbolName, time, title } from "../format";
import { pageHref, positionHref } from "../pages";
import { Badge } from "../ui/Badge";
import { Button, ButtonLink } from "../ui/Button";
import { Input } from "../ui/Field";
import { Segmented } from "../ui/Segmented";
import { cx, toneText, type Tone } from "../ui/tone";

const feeds: Record<FeedStatus, [string, Tone]> = {
  live: ["Live quotes", "pos"],
  delayed: ["Delayed", "warn"],
  stale: ["Stale", "warn"],
  offline: ["Offline", "neg"],
  unknown: ["Quote feed –", "muted"],
};

/** When the quotes are from, or why there are none. */
function feedDetail(desk: Desk): string {
  if (!desk.health) return desk.connectionError ?? "Connecting to the local host…";
  const at = desk.underlying?.quoteAt ?? desk.health.stream.lastQuoteAt;
  return `Quotes ${time(at)}`;
}

/** The builder's symbol, its underlying, and which view of it shows. */
export function SymbolBar({
  desk,
  symbolInput,
  openStrategies,
}: {
  desk: Desk;
  symbolInput: RefObject<HTMLInputElement | null>;
  openStrategies: () => void;
}) {
  const [feed, feedTone] = feeds[desk.feed];
  const quote = desk.underlying;
  const position = desk.position;
  const change = quote?.change ?? null;
  const tone = !change ? "secondary" : change > 0 ? "pos" : "neg";
  return (
    // Its parts wrap with the rest of the header, not as one block.
    <div role="group" aria-label="Underlying" className="contents">
      {position && (
        <span className="flex min-w-0 items-center gap-2">
          <a
            href={positionHref(position.positionId)}
            title="Show this position on the Positions page"
            className="truncate text-lg font-semibold text-accent hover:underline"
          >
            {position.name}
          </a>
          <Badge tone={position.mode === "live" ? "warn" : "info"}>{title(position.mode)}</Badge>
          <ButtonLink
            variant="soft"
            size="xs"
            href={pageHref("builder")}
            title="Leave this position for an order without one. Its new order is kept."
          >
            New trade
          </ButtonLink>
          <strong className="text-lg font-semibold">{symbolName(desk.symbol)}</strong>
        </span>
      )}
      {!position && <form
        className="flex items-center gap-1.5"
        onSubmit={(event) => {
          event.preventDefault();
          desk.loadSymbol();
          symbolInput.current?.blur();
        }}
      >
        <Input
          ref={symbolInput}
          className="max-w-24 font-semibold uppercase"
          aria-label="Symbol"
          title="Symbol ( / )"
          spellCheck={false}
          value={desk.symbolInput}
          disabled={desk.builderLocked}
          onChange={(event) => desk.setSymbolInput(event.target.value)}
        />
        <Button disabled={desk.builderLocked}>Load</Button>
      </form>}
      <span className="text-2xl font-semibold">{known(desk.spot, groupedPrice)}</span>
      <span className={cx("font-medium", toneText[tone])}>
        {known(change, (value) => signed(value / 10_000, 2))}{" "}
        {known(quote?.changePercent, (percent) => `(${signed(percent, 2)}%)`)}
      </span>
      <Badge tone={feedTone} title={feedDetail(desk)}>
        {feed}
      </Badge>
      <Button
        icon="plus"
        variant={desk.allLegs.length === 0 ? "primary" : "secondary"}
        disabled={desk.builderLocked || !desk.health || !desk.expirations}
        onClick={openStrategies}
      >
        Add strategy
      </Button>
      <Segmented
        label="View"
        value={desk.view}
        onChange={(view) => desk.setView(view)}
        options={[
          { value: "builder", name: "Builder" },
          { value: "chain", name: "Chain" },
        ]}
      />
    </div>
  );
}
