import { useEffect, useRef } from "react";

import type { Expiration, ExpirationKey } from "../api.gen";
import { keyId, sameKey, type Desk } from "../desk";
import { dayName, easternTime, expiry, monthName, UNKNOWN, symbolName } from "../format";
import { expiryColor } from "../expiry";
import { CardHeader } from "../ui/Card";
import { cx } from "../ui/tone";
import { useDragScroll } from "../ui/useDragScroll";

/** Kept clear of the fades at either end. */
const FADE_PX = 48;
const weekdayName = new Intl.DateTimeFormat("en-US", { weekday: "long", timeZone: "UTC" });

/** Days to expiry of the legs' and holdings' expiries, else of the active one. */
function dayCounts(desk: Desk, expirations: Expiration[]): string {
  const keys = [...desk.allLegs, ...desk.holdings].flatMap((each) =>
    each.contract ? [each.contract.expiration.key] : [],
  );
  const wanted = keys.length > 0 ? keys : desk.activeExpiry ? [desk.activeExpiry] : [];
  const days = expirations
    .filter((item) => wanted.some((key) => sameKey(item.key, key)))
    .flatMap((item) => item.daysToExpiration ?? []);
  return [...new Set(days)].map((count) => `${count}d`).join(", ") || UNKNOWN;
}

export function Expirations({ desk }: { desk: Desk }) {
  const expirations = desk.expirations;
  return (
    <section aria-label="Expirations" className="pb-2">
      <CardHeader
        title="Expirations"
        note={expirations ? dayCounts(desk, expirations) : UNKNOWN}
      />
      {expirations ? (
        <ExpirationStrip desk={desk} expirations={expirations} selected={desk.activeExpiry} onSelect={(key) => desk.selectExpiry(key)} />
      ) : (
        <p className="px-3 py-2 text-muted">
          {desk.marketError ?? (desk.health ? "Loading expirations…" : UNKNOWN)}
        </p>
      )}
    </section>
  );
}

export function ExpirationStrip({
  desk,
  expirations,
  selected,
  onSelect,
  inMenu = false,
}: {
  desk: Desk;
  expirations: Expiration[];
  selected: ExpirationKey | null;
  onSelect: (key: ExpirationKey) => void;
  inMenu?: boolean;
}) {
  const { ref, more, handlers } = useDragScroll<HTMLDivElement>();
  const active = useRef<HTMLButtonElement>(null);
  const activeId = selected && keyId(selected);

  useEffect(() => {
    const [strip, day] = [ref.current, active.current];
    if (!activeId || !strip || !day) return;
    // Only the strip moves: `scrollIntoView` would also scroll the page.
    const [box, at] = [strip.getBoundingClientRect(), day.getBoundingClientRect()];
    if (at.left < box.left + FADE_PX) strip.scrollLeft += at.left - box.left - FADE_PX;
    else if (at.right > box.right - FADE_PX) strip.scrollLeft += at.right - box.right + FADE_PX;
  }, [activeId, ref]);

  const today = easternTime(desk.now()).date;
  const months = new Map<string, Expiration[]>();
  for (const item of expirations) {
    const month = item.key.date.slice(0, 7);
    const items = months.get(month);
    if (items) items.push(item);
    else months.set(month, [item]);
  }
  return (
    <div
      ref={ref}
      {...handlers}
      data-more-left={more.left}
      data-more-right={more.right}
      className="flex min-w-0 cursor-grab touch-pan-x gap-1 overflow-x-auto px-3 fade-x scrollbar-none select-none"
    >
      {[...months].map(([month, items]) => (
        <div key={month} className="flex shrink-0 flex-col gap-1">
          <span className="rounded-sm bg-raised px-2 text-center text-xs font-medium whitespace-nowrap text-secondary">
            {monthName(items[0]!.key.date, today)}
          </span>
          <div className="flex justify-center gap-0.5">
            {items.map((item) => {
              const color = desk.expiryIndex(item.key);
              const isActive = sameKey(selected, item.key);
              const weekday = weekdayName.format(new Date(item.key.date));
              return (
                <button
                  key={keyId(item.key)}
                  role={inMenu ? "menuitem" : undefined}
                  ref={isActive ? active : null}
                  className={cx(
                    "inline-flex h-6 min-w-7 shrink-0 items-baseline justify-center gap-0.5 rounded-md px-1 text-sm focus-visible:-outline-offset-2 aria-pressed:inset-ring-2 aria-pressed:inset-ring-accent",
                    color === null
                      ? "font-medium hover:enabled:bg-hover"
                      : `bg-expiry font-bold text-on-expiry ${expiryColor(color)}`,
                    // The ring must also show on a filled day.
                    color !== null && isActive
                      ? "border-2 border-accent leading-5 aria-pressed:inset-ring-surface"
                      : "leading-6",
                  )}
                  title={`${weekday}, ${expiry(item.key)} ${symbolName(item.key.root)}`}
                  aria-label={`${dayName(item.key.date)}${item.key.settlement === "am" ? " AM" : ""} ${symbolName(item.key.root)}`}
                  aria-pressed={isActive}
                  disabled={desk.builderLocked}
                  onClick={() => onSelect(item.key)}
                >
                  {Number(item.key.date.slice(8))}
                  {item.key.settlement === "am" && <small className="text-2xs">AM</small>}
                </button>
              );
            })}
          </div>
        </div>
      ))}
    </div>
  );
}
