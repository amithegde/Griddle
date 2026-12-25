import { useEffect, useRef } from "react";

import type { Desk, StrikeRow } from "../desk";
import { known, price, strike, symbolName } from "../format";

const TITLES = ["CALL Δ", "IV", "BID", "ASK", "STRIKE", "BID", "ASK", "IV", "PUT Δ"];

export function Chain({ desk }: { desk: Desk }) {
  const spot = desk.spot;
  const spotRow = useRef<HTMLDivElement>(null);
  const centered = useRef<number | null>(null);
  const hasSpotRow = spot !== null && desk.chain.length > 0;

  useEffect(() => {
    if (hasSpotRow && centered.current !== desk.marketView) {
      centered.current = desk.marketView;
      spotRow.current?.scrollIntoView?.({ block: "center" });
    }
  }, [hasSpotRow, desk.marketView]);

  const divider = spot === null ? -1 : desk.chain.findIndex((row) => row.strike >= spot);
  const rows = desk.chain.map((row) => <Row key={row.strike} desk={desk} row={row} />);
  if (spot !== null) {
    rows.splice(
      divider < 0 ? rows.length : divider,
      0,
      <div key="spot" ref={spotRow} className="chain-spot">
        {symbolName(desk.symbol)} {price(spot)}
      </div>,
    );
  }
  return (
    <div className={`chain panel ${desk.health ? "" : "offline"}`}>
      <div className="chain-row chain-head">
        {TITLES.map((text, index) => (
          <span key={index} className="label">
            {text}
          </span>
        ))}
      </div>
      {desk.chain.length === 0 ? (
        <div className="empty">
          {desk.marketError ??
            (!desk.health
              ? "Connect to the local host to load the option chain."
              : desk.marketLoading
                ? "Loading option chain…"
                : "No listed contracts.")}
        </div>
      ) : (
        <div className="chain-body">{rows}</div>
      )}
    </div>
  );
}

function Row({ desk, row }: { desk: Desk; row: StrikeRow }) {
  const side = (right: "call" | "put") => {
    const entry = row[right];
    const quote = entry?.quote;
    const itm =
      desk.spot !== null && (right === "put" ? row.strike > desk.spot : row.strike < desk.spot);
    const className = itm ? `itm-${right}` : "";
    const delta = (
      <span key="delta" className={className}>
        {known(quote?.delta, (value) => value.toFixed(2))}
      </span>
    );
    const iv = (
      <span key="iv" className={className}>
        {known(quote?.impliedVolatility, (value) => `${(value * 100).toFixed(1)}%`)}
      </span>
    );
    const button = (kind: "bid" | "ask") => {
      const amount = quote?.[kind] ?? null;
      const usable = entry && amount !== null && desk.health && !desk.builderLocked;
      return (
        <span key={kind} className={className}>
          {usable ? (
            <button
              className={`quote ${kind === "ask" ? "pos" : "neg"}`}
              aria-label={`${kind === "ask" ? "Buy" : "Sell"} ${strike(row.strike)} ${right}`}
              onClick={() =>
                desk.addLeg(entry.contract, kind === "ask" ? "buyToOpen" : "sellToOpen")
              }
            >
              {price(amount)}
            </button>
          ) : (
            <span className="muted">{known(amount, price)}</span>
          )}
        </span>
      );
    };
    return right === "call"
      ? [delta, iv, button("bid"), button("ask")]
      : [button("bid"), button("ask"), iv, delta];
  };
  return (
    <div className="chain-row">
      {side("call")}
      <span className="chain-strike">{strike(row.strike)}</span>
      {side("put")}
    </div>
  );
}
