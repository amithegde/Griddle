import {
  useEffect,
  useReducer,
  useRef,
  useState,
  type KeyboardEvent,
  type PointerEvent,
} from "react";

import { isBuy, type Desk, type Leg, type StrikeRow } from "../desk";
import { contractName, easternTime, shortDate, strike, UNKNOWN, symbolName } from "../format";
import { clampCenter, commonStep, labelStep, nearest, spread, STEP_PX } from "../strikes";
import { AddMenu } from "./AddMenu";
import { LegMenu } from "./LegMenu";
import type { Anchor } from "./Menu";
import { DRAG_PX } from "./useDragScroll";
import { useSize } from "./useSize";

/** Five points in API units, until a chain says otherwise. */
const FALLBACK_STEP = 50_000;
/** Kept clear of the fades at either end. */
const EDGE = 40;
const AXIS_Y = 48;

type Drag = { x: number; moved: boolean; dismissing: boolean } & (
  | { kind: "pan"; center: number }
  | { kind: "leg"; id: number; strike: number }
);

type Open = { anchor: Anchor } & ({ kind: "add"; strike: number } | { kind: "leg"; id: number });

interface Chip {
  leg: Leg;
  index: number;
  at: number;
  buy: boolean;
  text: string;
  width: number;
  /** Why its quote may not be trusted. */
  doubt: string | null;
}

/** The strike number line. `places` keeps each symbol's scroll position. */
export function Strikes({ desk, places }: { desk: Desk; places: Map<string, number> }) {
  const line = useRef<HTMLDivElement>(null);
  const { width } = useSize(line, 800, 96);
  const [, redraw] = useReducer((count: number) => count + 1, 0);
  const [hover, setHover] = useState<number | null>(null);
  const [open, setOpen] = useState<Open | null>(null);
  const drag = useRef<Drag | null>(null);
  /** The press that dismissed a leg menu, so it does not also open the add menu. */
  const dismissed = useRef<Event | null>(null);
  const [lastStep, setLastStep] = useState(FALLBACK_STEP);

  const rows = desk.chain;
  const strikes = rows.map((row) => row.strike);
  const spot = desk.spot;
  // The last usual step holds the scale while a chain loads.
  const found = strikes.length > 1 ? commonStep(strikes, spot ?? strikes[0]!) : null;
  if (found !== null && found !== lastStep) setLastStep(found);
  const step = found ?? lastStep;
  const scale = STEP_PX / step;
  const symbol = desk.symbol;
  if (!places.has(symbol) && spot !== null && strikes.length > 0) places.set(symbol, spot);
  const clamped = (value: number) =>
    strikes.length === 0
      ? value
      : clampCenter(value, strikes[0]!, strikes.at(-1)!, Math.max(width / 2 - EDGE, 0) / scale);
  const center = clamped(places.get(symbol) ?? spot ?? 0);
  const x = (price: number) => width / 2 + (price - center) * scale;

  const scrollTo = (price: number) => {
    places.set(symbol, clamped(price));
    setOpen(null);
    redraw();
  };

  // React's wheel listener is passive and could not stop the page scrolling.
  const wheeled = useRef<(by: number) => void>(() => {});
  useEffect(() => {
    wheeled.current = (by) => scrollTo(center + by / scale);
  });
  useEffect(() => {
    const element = line.current;
    if (!element) return;
    const wheel = (event: WheelEvent) => {
      event.preventDefault();
      wheeled.current(
        Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY,
      );
    };
    element.addEventListener("wheel", wheel, { passive: false });
    return () => element.removeEventListener("wheel", wheel);
  }, []);

  const openIndex = open?.kind === "leg" ? desk.legIndex(open.id) : -1;
  const openRow = open?.kind === "add" ? rows.find((row) => row.strike === open.strike) : undefined;
  const gone = open !== null && (desk.builderLocked || (openIndex < 0 && !openRow));
  // Forgotten, so a strike that is listed again does not reopen it.
  if (gone) setOpen(null);

  const local = (event: PointerEvent) =>
    event.clientX - (line.current?.getBoundingClientRect().left ?? 0);
  const rowAt = (at: number): StrikeRow | undefined =>
    nearest(rows, center + (at - width / 2) / scale, (row) => row.strike);
  const anchorAt = (at: number, top: number, bottom: number): Anchor => {
    const box = line.current!.getBoundingClientRect();
    return { left: box.left + at, right: box.left + at, top: box.top + top, bottom: box.top + bottom };
  };

  const openLeg = (id: number, element: HTMLElement) => {
    element.focus({ preventScroll: true });
    desk.selectLeg(desk.legIndex(id));
    const box = element.getBoundingClientRect();
    setOpen({ kind: "leg", id, anchor: box });
  };

  const down = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    const chip = (event.target as Element).closest("[data-leg]")?.getAttribute("data-leg");
    const leg = desk.legs[desk.legIndex(Number(chip ?? -1))];
    const dismissing = dismissed.current === event.nativeEvent;
    dismissed.current = null;
    const start = { x: event.clientX, moved: false, dismissing };
    drag.current =
      leg && !desk.builderLocked
        ? { ...start, kind: "leg", id: leg.id, strike: leg.contract.strike }
        : { ...start, kind: "pan", center };
    event.currentTarget.setPointerCapture?.(event.pointerId);
  };

  const move = (event: PointerEvent<HTMLDivElement>) => {
    const current = drag.current;
    if (!current || event.buttons === 0) {
      const onChip = (event.target as Element).closest(".leg-chip") !== null;
      setHover(onChip ? null : (rowAt(local(event))?.strike ?? null));
      return;
    }
    const by = event.clientX - current.x;
    if (!current.moved && Math.abs(by) < DRAG_PX) return;
    current.moved = true;
    setHover(null);
    if (current.kind === "pan") {
      scrollTo(current.center - by / scale);
      return;
    }
    const index = desk.legIndex(current.id);
    const leg = desk.legs[index];
    if (!leg) return;
    setOpen(null);
    // Only strikes listed for the leg's own expiry.
    const listed = desk
      .chainFor(leg.contract.expiration.key)
      .flatMap((row) => {
        const contract = row[leg.contract.right]?.contract;
        return contract ? [contract] : [];
      });
    const target = nearest(listed, current.strike + by / scale, (contract) => contract.strike);
    if (target) desk.moveStrike(index, target);
  };

  const up = (event: PointerEvent<HTMLDivElement>) => {
    const current = drag.current;
    drag.current = null;
    if (!current || current.moved || Math.abs(event.clientX - current.x) >= DRAG_PX) return;
    if (current.kind === "leg") {
      const chip = line.current?.querySelector<HTMLElement>(`[data-leg="${current.id}"]`);
      if (chip) openLeg(current.id, chip);
      return;
    }
    const row = rowAt(local(event));
    if (!row || current.dismissing || desk.builderLocked) return;
    line.current?.focus({ preventScroll: true });
    desk.selectLeg(null);
    setOpen({ kind: "add", strike: row.strike, anchor: anchorAt(x(row.strike), 20, AXIS_Y + 16) });
  };

  const keydown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.target !== event.currentTarget) return;
    const by = event.key === "ArrowLeft" ? -5 : event.key === "ArrowRight" ? 5 : 0;
    if (by === 0) return;
    event.preventDefault();
    scrollTo(center + by * step);
  };

  const every = labelStep(step);
  const today = easternTime(desk.now()).date;
  const chips: Chip[] = desk.legs.map((leg, index) => {
    const count = leg.order.quantity === 1 ? "" : `${leg.order.quantity}x `;
    const text = `${count}${contractName(leg.contract)}`;
    const quote = desk.quote(leg.order.symbol);
    const doubt =
      quote?.bid === 0 ? "The bid is zero." : quote?.feed === "stale" ? "The quote is stale." : null;
    return {
      leg,
      index,
      at: x(leg.contract.strike),
      buy: isBuy(leg.order.instruction),
      text,
      width: Math.round(text.length * 7.6 + 18) + (doubt ? 14 : 0),
      doubt,
    };
  });
  const inView = (chip: Chip) => chip.at >= 0 && chip.at <= width;
  // Chips that would overlap on a side are moved apart; their pointers stay put.
  const lefts = new Map<number, number>();
  for (const buy of [true, false]) {
    const side = chips.filter((chip) => chip.buy === buy && inView(chip));
    const placed = spread(
      side.map((chip) => ({ center: chip.at, width: chip.width })),
      4,
      4,
      width - 4,
    );
    side.forEach((chip, at) => lefts.set(chip.leg.id, placed[at]!));
  }

  const describe = (chip: Chip) => {
    const color = desk.expiryIndex(chip.leg.contract.expiration.key) ?? 0;
    const date = shortDate(chip.leg.contract.expiration.key.date, today);
    return {
      date,
      className: [
        "leg-chip",
        chip.leg.contract.right,
        chip.buy ? "long" : "short",
        `expiry-${(color % 4) + 1}`,
        chip.leg.excluded ? "excluded" : "",
        desk.selectedLeg === chip.index ? "selected" : "",
      ].join(" "),
      label: `${chip.buy ? "Long" : "Short"} ${chip.text} ${date}${chip.leg.excluded ? ", excluded" : ""}`,
    };
  };

  const hovered = hover === null ? null : x(hover);
  return (
    <section className={`strikes panel-part ${desk.health ? "" : "offline"}`}>
      <span className="label strikes-label">
        STRIKES
        {desk.marketError && strikes.length > 0 && <em className="neg"> {desk.marketError}</em>}
      </span>
      <div
        ref={line}
        className="strike-line"
        role="group"
        aria-label="Strike line"
        tabIndex={0}
        onPointerDown={down}
        onPointerMove={move}
        onPointerUp={up}
        onPointerCancel={() => (drag.current = null)}
        onPointerLeave={() => setHover(null)}
        onKeyDown={keydown}
      >
        <div className="ticks">
          {strikes.map((value) => {
            const at = x(value);
            if (at < -20 || at > width + 20) return null;
            const labelled = value % every === 0;
            return (
              <span key={value} className={`tick ${labelled ? "major" : ""}`} style={{ left: at }}>
                {labelled && <span>{strike(value)}</span>}
              </span>
            );
          })}
        </div>
        {strikes.length === 0 && (
          <p className="strip-empty">
            {desk.marketError ??
              (!desk.health
                ? UNKNOWN
                : desk.marketLoading || !desk.activeExpiry
                  ? "Loading strikes…"
                  : "No listed strikes.")}
          </p>
        )}
        {spot !== null && strikes.length > 0 && x(spot) >= 0 && x(spot) <= width && (
          <span className="spot-mark" style={{ left: x(spot) }}>
            <span>{symbolName(desk.symbol)}</span>
          </span>
        )}
        {hovered !== null && (
          <span className="tick-hover" style={{ left: hovered }}>
            <span>{strike(hover!)}</span>
          </span>
        )}
        {chips.filter(inView).map((chip) => {
          const { date, className, label } = describe(chip);
          const { doubt } = chip;
          const left = lefts.get(chip.leg.id)!;
          return (
            <button
              key={chip.leg.id}
              data-leg={chip.leg.id}
              className={className}
              style={{ left, width: chip.width }}
              aria-label={label}
              aria-haspopup="menu"
              title={doubt ?? undefined}
              // A pointer click is handled on release; this is the keyboard's.
              onClick={(event) => event.detail === 0 && openLeg(chip.leg.id, event.currentTarget)}
            >
              <span className="chip-badge">{date}</span>
              {chip.text}
              {doubt && <span className="chip-warn">!</span>}
              <span
                className="chip-pointer"
                style={{ left: Math.max(8, Math.min(chip.at - left, chip.width - 8)) }}
              />
            </button>
          );
        })}
        {chips
          .filter((chip) => !inView(chip))
          .map((chip) => {
            const { className, label } = describe(chip);
            const before = chip.at < 0;
            const stacked = chips
              .slice(0, chip.index)
              .filter((each) => !inView(each) && each.buy === chip.buy && each.at < 0 === before);
            return (
              <button
                key={chip.leg.id}
                className={`${className} pinned ${before ? "pin-left" : "pin-right"}`}
                style={{ [before ? "left" : "right"]: 2 + stacked.length * 58 }}
                aria-label={`Show ${label}`}
                onPointerDown={(event) => event.stopPropagation()}
                onPointerUp={(event) => event.stopPropagation()}
                onClick={() => scrollTo(chip.leg.contract.strike)}
              >
                {before ? "‹ " : ""}
                {contractName(chip.leg.contract)}
                {before ? "" : " ›"}
              </button>
            );
          })}
      </div>
      {!gone && open?.kind === "add" && openRow && (
        <AddMenu desk={desk} row={openRow} anchor={open.anchor} onClose={() => setOpen(null)} />
      )}
      {!gone && open?.kind === "leg" && (
        <LegMenu
          key={open.id}
          desk={desk}
          index={openIndex}
          anchor={open.anchor}
          onClose={(press) => {
            dismissed.current = press ?? null;
            setOpen(null);
          }}
        />
      )}
    </section>
  );
}
