import { useEffect, useRef } from "react";

import type { Desk, StrikeRow } from "../desk";
import { grouped, known, price, strike, symbolName } from "../format";
import { Card, Empty } from "../ui/Card";
import { cx } from "../ui/tone";

const CALLS = ["OI", "Delta", "IV", "Bid", "Ask"];
const TITLES = [...CALLS, "Strike", "Bid", "Ask", "IV", "Delta", "OI"];
const COLUMNS = "grid grid-cols-11";

export function Chain({ desk }: { desk: Desk }) {
  const spot = desk.spot;
  const body = useRef<HTMLDivElement>(null);
  const spotRow = useRef<HTMLDivElement>(null);
  const centered = useRef<number | null>(null);
  const hasSpotRow = spot !== null && desk.chain.length > 0;

  useEffect(() => {
    const [list, row] = [body.current, spotRow.current];
    if (hasSpotRow && list && row && centered.current !== desk.marketView) {
      centered.current = desk.marketView;
      // Only the list moves: `scrollIntoView` would also scroll the page.
      list.scrollTop = row.offsetTop - (list.clientHeight - row.offsetHeight) / 2;
    }
  }, [hasSpotRow, desk.marketView]);

  const divider = spot === null ? -1 : desk.chain.findIndex((row) => row.strike >= spot);
  const rows = desk.chain.map((row) => <Row key={row.strike} desk={desk} row={row} />);
  if (spot !== null) {
    rows.splice(
      divider < 0 ? rows.length : divider,
      0,
      <div
        key="spot"
        ref={spotRow}
        className="bg-selected text-center leading-6 font-semibold text-ink"
      >
        {symbolName(desk.symbol)} {price(spot)}
      </div>,
    );
  }
  return (
    <Card
      label="Option chain"
      className={cx(
        "flex min-h-0 flex-1 flex-col overflow-hidden text-sm",
        !desk.health && "opacity-65",
      )}
    >
      <div className="shrink-0 border-b border-line bg-raised pr-[var(--gutter)] text-xs text-secondary [--gutter:11px]">
        <div className={cx(COLUMNS, "h-5 items-end text-center font-semibold")}>
          <span className="col-span-5">Calls</span>
          <span />
          <span className="col-span-5">Puts</span>
        </div>
        <div className={cx(COLUMNS, "h-5 items-center text-center")}>
          {TITLES.map((text, index) => (
            <span key={index}>{text}</span>
          ))}
        </div>
      </div>
      {desk.chain.length === 0 ? (
        <Empty>
          {desk.marketError ??
            (!desk.health
              ? "Connect to the local host to load the option chain."
              : desk.marketLoading
                ? "Loading option chain…"
                : "No listed contracts.")}
        </Empty>
      ) : (
        <div
          ref={body}
          className="relative min-h-0 flex-1 overflow-y-auto overscroll-contain [scrollbar-gutter:stable] [scrollbar-width:thin]"
        >
          {rows}
        </div>
      )}
    </Card>
  );
}

function Row({ desk, row }: { desk: Desk; row: StrikeRow }) {
  const side = (right: "call" | "put") => {
    const entry = row[right];
    const quote = entry?.quote;
    const itm =
      desk.spot !== null && (right === "put" ? row.strike > desk.spot : row.strike < desk.spot);
    const cell = cx(
      "flex items-center justify-center",
      itm && (right === "call" ? "bg-call/8" : "bg-put/8"),
    );
    const text = (name: string, value: string) => (
      <span key={name} className={cell}>
        {value}
      </span>
    );
    const button = (kind: "bid" | "ask") => {
      const amount = quote?.[kind] ?? null;
      const usable = entry && amount !== null && desk.health && !desk.builderLocked;
      const buys = kind === "ask";
      return (
        <span key={kind} className={cell}>
          {usable ? (
            <button
              className={cx(
                "size-full font-medium focus-visible:-outline-offset-2",
                buys ? "text-pos hover:bg-pos/15" : "text-neg hover:bg-neg/15",
              )}
              aria-label={`${buys ? "Buy" : "Sell"} ${strike(row.strike)} ${right}`}
              onClick={() => desk.addLeg(entry.contract, buys ? "buyToOpen" : "sellToOpen")}
            >
              {price(amount)}
            </button>
          ) : (
            <span className="text-muted">{known(amount, price)}</span>
          )}
        </span>
      );
    };
    const outer = [
      text("oi", known(quote?.openInterest, (value) => grouped(value, 0))),
      text("delta", known(quote?.delta, (value) => value.toFixed(2))),
      text("iv", known(quote?.impliedVolatility, (value) => `${(value * 100).toFixed(1)}%`)),
    ];
    const quotes = [button("bid"), button("ask")];
    return right === "call" ? [...outer, ...quotes] : [...quotes, ...outer.reverse()];
  };
  return (
    // Long chains only lay out the rows in view.
    <div
      className={cx(
        COLUMNS,
        "h-6 border-b border-line [contain-intrinsic-size:auto_24px] [content-visibility:auto]",
      )}
    >
      {side("call")}
      <span className="flex items-center justify-center bg-raised font-semibold">
        {strike(row.strike)}
      </span>
      {side("put")}
    </div>
  );
}
