import type { Expiration } from "../api.gen";
import { sameKey, type Desk } from "../desk";
import { expiry, known, UNKNOWN } from "../format";

export function ExpiryStrip({ desk }: { desk: Desk }) {
  const expirations = desk.expirations;
  if (!expirations) {
    return (
      <div className="expiries">
        <span className="label">EXPIRY</span>
        <span className="muted">
          {desk.marketError ?? (desk.health ? "Loading expirations…" : UNKNOWN)}
        </span>
      </div>
    );
  }
  const used = expirations.filter(
    (item) =>
      sameKey(desk.activeExpiry, item.key) ||
      desk.legs.some((leg) => sameKey(leg.contract.expiration.key, item.key)),
  );
  const months = new Map<string, Expiration[]>();
  for (const item of expirations) {
    const month = item.key.date.slice(0, 7);
    months.set(month, [...(months.get(month) ?? []), item]);
  }
  return (
    <div className="expiries">
      <div className="dte">
        <span className="label">EXPIRY</span>
        <span>
          {used.map((item) => known(item.daysToExpiration, (days) => `${days}d`)).join(" · ") ||
            UNKNOWN}
        </span>
      </div>
      <div className="months">
        {[...months].map(([month, items]) => (
          <div key={month} className="month">
            <span className="label">{month}</span>
            <div>
              {items.map((item) => {
                const color = desk.expiryIndex(item.key);
                return (
                  <button
                    key={`${item.key.date} ${item.key.root} ${item.key.settlement}`}
                    className={`button chip ${color === null ? "" : `expiry-fill-${(color % 4) + 1}`}`}
                    title={`${expiry(item.key)} ${item.key.root}`}
                    aria-pressed={sameKey(desk.activeExpiry, item.key)}
                    disabled={desk.builderLocked}
                    onClick={() => desk.selectExpiry(item.key)}
                  >
                    {item.key.date.slice(8)}
                    {item.key.settlement === "am" ? " AM" : ""}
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
