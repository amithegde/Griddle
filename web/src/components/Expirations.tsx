import { useEffect, useRef } from "react";

import type { Expiration } from "../api.gen";
import { keyId, sameKey, type Desk } from "../desk";
import { dayName, easternTime, expiry, monthName, UNKNOWN, symbolName } from "../format";
import { useDragScroll } from "./useDragScroll";

/** Days to expiry of the legs' expiries, else of the active one. */
function dayCounts(desk: Desk, expirations: Expiration[]): string {
  const keys = desk.legs.map((leg) => leg.contract.expiration.key);
  const wanted = keys.length > 0 ? keys : desk.activeExpiry ? [desk.activeExpiry] : [];
  const days = expirations
    .filter((item) => wanted.some((key) => sameKey(item.key, key)))
    .flatMap((item) => item.daysToExpiration ?? []);
  return [...new Set(days)].map((count) => `${count}d`).join(", ") || UNKNOWN;
}

export function Expirations({ desk }: { desk: Desk }) {
  const expirations = desk.expirations;
  const picking = desk.pickingName;
  return (
    <section className={`expirations panel-part ${picking ? "picking" : ""}`}>
      <div className="part-head">
        {picking ? (
          <span className="pick-prompt" role="status">
            Pick a date for {picking}
          </span>
        ) : (
          <span className="label">
            EXPIRATIONS: <strong>{expirations ? dayCounts(desk, expirations) : UNKNOWN}</strong>
          </span>
        )}
        <div className="segmented" role="group" aria-label="View">
          {(["builder", "chain"] as const).map((view) => (
            <button
              key={view}
              className="segment"
              aria-pressed={desk.view === view}
              onClick={() => desk.setView(view)}
            >
              {view === "builder" ? "Builder" : "Chain"}
            </button>
          ))}
        </div>
      </div>
      {expirations ? (
        <Strip desk={desk} expirations={expirations} />
      ) : (
        <p className="strip-empty">
          {desk.marketError ?? (desk.health ? "Loading expirations…" : UNKNOWN)}
        </p>
      )}
    </section>
  );
}

function Strip({ desk, expirations }: { desk: Desk; expirations: Expiration[] }) {
  const { ref, more, handlers } = useDragScroll<HTMLDivElement>();
  const active = useRef<HTMLButtonElement>(null);
  const activeId = desk.activeExpiry && keyId(desk.activeExpiry);

  useEffect(() => {
    if (activeId) active.current?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  }, [activeId]);

  const today = easternTime(desk.now()).date;
  const months = new Map<string, Expiration[]>();
  for (const item of expirations) {
    const month = item.key.date.slice(0, 7);
    const items = months.get(month);
    if (items) items.push(item);
    else months.set(month, [item]);
  }
  return (
    <div className={`strip ${more.left ? "more-left" : ""} ${more.right ? "more-right" : ""}`}>
      <div className="strip-scroll" ref={ref} {...handlers}>
        {[...months].map(([month, items]) => (
          <div key={month} className="month">
            <span className="month-bar">{monthName(items[0]!.key.date, today)}</span>
            <div className="days">
              {items.map((item) => {
                const color = desk.expiryIndex(item.key);
                const isActive = sameKey(desk.activeExpiry, item.key);
                return (
                  <button
                    key={keyId(item.key)}
                    ref={isActive ? active : null}
                    className={`day ${color === null ? "" : `used expiry-${(color % 4) + 1}`}`}
                    title={`${expiry(item.key)} ${symbolName(item.key.root)}`}
                    aria-label={`${dayName(item.key.date)}${item.key.settlement === "am" ? " AM" : ""} ${symbolName(item.key.root)}`}
                    aria-pressed={isActive}
                    disabled={desk.builderLocked}
                    onClick={() => desk.selectExpiry(item.key)}
                  >
                    {Number(item.key.date.slice(8))}
                    {item.key.settlement === "am" && <small>AM</small>}
                  </button>
                );
              })}
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}
