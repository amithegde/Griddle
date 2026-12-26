import {
  useEffect,
  useReducer,
  useRef,
  useState,
  type KeyboardEvent,
  type PointerEvent,
} from "react";

import type { FeedStatus } from "../api.gen";
import { isBuy, type Desk, type Leg, type StrikeRow } from "../desk";
import { contractName, easternTime, groupedPrice, shortDate, strike, UNKNOWN, symbolName } from "../format";
import { clampCenter, commonStep, labelStep, nearest, placeBeside, spread, STEP_PX } from "../strikes";
import { AddMenu } from "./AddMenu";
import { LegMenu } from "./LegMenu";
import { expiryColor } from "../expiry";
import type { Anchor } from "../ui/Menu";
import { cx, toneText, type Tone } from "../ui/tone";
import { DRAG_PX } from "../ui/useDragScroll";
import { useSize } from "../ui/useSize";

/** Five points in API units, until a chain says otherwise. */
const FALLBACK_STEP = 50_000;
/** Kept clear of the fades at either end. */
const EDGE = 40;
const AXIS_Y = 48;

/** The spot's light, which pulses only while its price is live. */
const LIGHTS: Record<FeedStatus, Tone> = {
  live: "pos",
  delayed: "warn",
  stale: "warn",
  offline: "neg",
  unknown: "muted",
};
/** Room for the panel's title, which the spot's label must not cover. */
const TITLE = 68;
/** How far a chip's date sticks out at its right. */
const DATE = 8;
const GAP = 4;
/** A chip out of view, pinned at an edge. */
const PIN = 56;
const PINNED_EDGE = 2;

/** A leg's pill, whether at its strike or pinned at an edge. */
const PILL =
  "absolute z-2 flex cursor-grab items-center justify-center gap-0.5 rounded-full font-semibold whitespace-nowrap text-on-chip focus-visible:outline-offset-2";

type Drag = { pointer: number; x: number; moved: boolean; dismissing: boolean } & (
  | { kind: "pan"; center: number }
  | { kind: "leg"; id: number; strike: number }
);

type Open = { anchor: Anchor } & ({ kind: "add"; strike: number } | { kind: "leg"; id: number });

/** A contract the position already holds, shown behind the new order's legs. */
interface Ghost {
  symbol: string;
  at: number;
  long: boolean;
  text: string;
  width: number;
  color: number;
  right: "call" | "put";
}

interface Chip {
  leg: Leg;
  /** The number of its order, when there are several. */
  order: number | null;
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
  /** The leg being dragged, and where the others stood from their strikes when it began. */
  const [held, setHeld] = useState<{ id: number; shifts: Map<number, number> } | null>(null);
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
  const wheeled = useRef<(by: number) => boolean>(() => false);
  useEffect(() => {
    // Says whether it moved: at the last strike the wheel is the page's again.
    wheeled.current = (by) => {
      // A drag is measured from where the line stood when it began.
      if (drag.current) return true;
      if (clamped(center + by / scale) === center) return false;
      scrollTo(center + by / scale);
      return true;
    };
  });
  useEffect(() => {
    const element = line.current;
    if (!element) return;
    const wheel = (event: WheelEvent) => {
      const by = Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY;
      if (wheeled.current(by)) event.preventDefault();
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

  /** Its order becomes the current one, which the menu and a drag change. */
  const select = (id: number) => {
    const order = desk.orderOf(id);
    if (order) desk.selectOrder(order);
    desk.selectLeg(desk.legIndex(id));
  };

  const openLeg = (id: number, element: HTMLElement) => {
    element.focus({ preventScroll: true });
    select(id);
    const box = element.getBoundingClientRect();
    setOpen({ kind: "leg", id, anchor: box });
  };

  const down = (event: PointerEvent<HTMLDivElement>) => {
    // A second finger does not take over.
    if (event.button !== 0 || (drag.current && drag.current.pointer !== event.pointerId)) return;
    const chip = (event.target as Element).closest("[data-leg]")?.getAttribute("data-leg");
    const leg = desk.allLegs.find((each) => each.id === Number(chip ?? -1));
    const dismissing = dismissed.current === event.nativeEvent;
    dismissed.current = null;
    const start = { pointer: event.pointerId, x: event.clientX, moved: false, dismissing };
    drag.current =
      leg && !desk.builderLocked
        ? { ...start, kind: "leg", id: leg.id, strike: leg.contract.strike }
        : { ...start, kind: "pan", center };
    event.currentTarget.setPointerCapture?.(event.pointerId);
  };

  const release = () => {
    drag.current = null;
    setHeld(null);
  };

  const move = (event: PointerEvent<HTMLDivElement>) => {
    const current = drag.current;
    if (current && current.pointer !== event.pointerId) return;
    if (!current || event.buttons === 0) {
      // The button went up where this could not hear it.
      if (current) release();
      const onChip = (event.target as Element).closest("[data-chip]") !== null;
      setHover(onChip ? null : (rowAt(local(event))?.strike ?? null));
      return;
    }
    const by = event.clientX - current.x;
    if (!current.moved && Math.abs(by) < DRAG_PX) return;
    if (!current.moved && current.kind === "leg") {
      const { id } = current;
      setHeld({
        id,
        shifts: new Map(
          chips.filter(inView).map((chip) => [chip.leg.id, lefts.get(chip.leg.id)! - chip.at]),
        ),
      });
      // The ring marks the leg that moves, not the one it passes.
      if (desk.selectedLeg !== null) select(id);
      else if (desk.legIndex(id) < 0) desk.selectOrder(desk.orderOf(id)!);
    }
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
    // Only strikes listed for the leg's own expiry, past those of other legs.
    const listed = desk
      .chainFor(leg.contract.expiration.key)
      .flatMap((row) => {
        const contract = row[leg.contract.right]?.contract;
        return contract && !desk.taken(leg, contract) ? [contract] : [];
      });
    const target = nearest(listed, current.strike + by / scale, (contract) => contract.strike);
    if (target) desk.moveStrike(index, target);
  };

  const up = (event: PointerEvent<HTMLDivElement>) => {
    const current = drag.current;
    if (current && current.pointer !== event.pointerId) return;
    release();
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
  const chips: Chip[] = desk.allLegs.map((leg) => {
    const count = leg.order.quantity === 1 ? "" : `${leg.order.quantity}x `;
    const text = `${count}${contractName(leg.contract)}`;
    const quote = desk.quote(leg.order.symbol);
    const doubt =
      quote?.bid === 0 ? "The bid is zero." : quote?.feed === "stale" ? "The quote is stale." : null;
    return {
      leg,
      order: desk.orders.length > 1 ? desk.orderNumber(desk.orderOf(leg.id)!) : null,
      at: x(leg.contract.strike),
      buy: isBuy(leg.order.instruction),
      text,
      width: Math.round(text.length * 7.6 + 18) + (doubt ? 14 : 0),
      doubt,
    };
  });
  const inView = (chip: { at: number }) => chip.at >= 0 && chip.at <= width;
  const ghosts: Ghost[] = desk.holdings.flatMap((holding) => {
    if (!holding.contract || holding.expired) return [];
    const count = Math.abs(holding.quantity) === 1 ? "" : `${Math.abs(holding.quantity)}x `;
    const text = `${count}${contractName(holding.contract)}`;
    return [{
      symbol: holding.symbol,
      at: x(holding.contract.strike),
      long: holding.quantity > 0,
      text,
      width: Math.round(text.length * 6.6 + 16),
      color: desk.expiryIndex(holding.contract.expiration.key) ?? 0,
      right: holding.contract.right,
    }];
  }).filter(inView);
  // Chips out of view are pinned at the edge they left by. One dragged there goes
  // after the others, which keep their places.
  const out = chips
    .filter((chip) => !inView(chip))
    .sort((a, b) => Number(a.leg.id === held?.id) - Number(b.leg.id === held?.id))
    .map((chip) => ({ chip, before: chip.at < 0 }));
  const pinned = (buy: boolean, before: boolean) =>
    out.filter((each) => each.chip.buy === buy && each.before === before);
  const pins = out.map(({ chip, before }) => {
    const place = pinned(chip.buy, before).findIndex((each) => each.chip === chip);
    const inset = PINNED_EDGE + place * (PIN + PINNED_EDGE);
    return { chip, before, left: before ? inset : width - inset - PIN };
  });
  // Chips that would overlap on a side are moved apart; their pointers stay put.
  // While one is dragged it passes over the others, which keep their places.
  const lefts = new Map<number, number>();
  for (const buy of [true, false]) {
    const side = chips.filter((chip) => chip.buy === buy && inView(chip));
    const placed = spread(
      side.map((chip) => ({ center: chip.at, width: chip.width })),
      GAP + DATE,
      GAP + pinned(buy, true).length * (PIN + PINNED_EDGE),
      width - GAP - DATE - pinned(buy, false).length * (PIN + PINNED_EDGE),
    );
    side.forEach((chip, at) => {
      const shift = chip.leg.id === held?.id ? -chip.width / 2 : held?.shifts.get(chip.leg.id);
      lefts.set(chip.leg.id, shift === undefined ? placed[at]! : chip.at + shift);
    });
  }
  // What is held makes way for the new order's legs, and stays behind them where no gap is left.
  const ghostLefts = new Map<string, number>();
  for (const long of [true, false]) {
    const side = ghosts.filter((ghost) => ghost.long === long);
    const placed = spread(
      side.map((ghost) => ({ center: ghost.at, width: ghost.width })), GAP, GAP, width - GAP,
    );
    const taken = [
      ...chips.flatMap((chip): [number, number][] => {
        const left = lefts.get(chip.leg.id);
        return chip.buy === long && left !== undefined && chip.leg.id !== held?.id
          ? [[left, left + chip.width + DATE]] : [];
      }),
      ...pins.flatMap(({ chip, left }): [number, number][] =>
        chip.buy === long ? [[left, left + PIN]] : [],
      ),
    ];
    side.forEach((ghost, at) => {
      const wanted = placed[at]!;
      const left = placeBeside(wanted + ghost.width / 2, ghost.width, taken, GAP, [GAP, width - GAP]) ?? wanted;
      ghostLefts.set(ghost.symbol, left);
      taken.push([left, left + ghost.width]);
    });
  }

  const selected = desk.selectedLeg === null ? null : desk.legs[desk.selectedLeg]?.id;
  const describe = (chip: Chip) => {
    const color = desk.expiryIndex(chip.leg.contract.expiration.key) ?? 0;
    const date = shortDate(chip.leg.contract.expiration.key.date, today);
    return {
      date,
      className: cx(
        PILL,
        expiryColor(color),
        chip.leg.contract.right === "call" ? "bg-call" : "bg-put",
        chip.leg.excluded && "opacity-45",
        selected === chip.leg.id && "ring-2 ring-ink",
        held?.id === chip.leg.id && "z-3",
        // An edge of its own over a leg of the same color.
        held?.id === chip.leg.id && selected !== chip.leg.id && "ring-2 ring-surface",
      ),
      label: `${chip.buy ? "Long" : "Short"} ${chip.text} ${date}${chip.order ? `, order ${chip.order}` : ""}${chip.leg.excluded ? ", excluded" : ""}`,
    };
  };

  const spotAt = spot !== null && strikes.length > 0 ? x(spot) : null;
  const spotText = spot === null ? "" : `${symbolName(desk.symbol)} ${groupedPrice(spot)}`;
  const spotWidth = Math.round(spotText.length * 7 + 28);
  // Clear of the legs, on the side where it stays nearer to spot.
  const labels = [true, false].flatMap((buy) => {
    if (spotAt === null) return [];
    const taken = [
      ...chips.flatMap((chip): [number, number][] => {
        const left = lefts.get(chip.leg.id);
        return chip.buy === buy && left !== undefined ? [[left, left + chip.width + DATE]] : [];
      }),
      ...pins.flatMap(({ chip, left }): [number, number][] =>
        chip.buy === buy ? [[left, left + PIN]] : [],
      ),
      ...ghosts.flatMap((ghost): [number, number][] => {
        const left = ghostLefts.get(ghost.symbol)!;
        return ghost.long === buy ? [[left, left + ghost.width]] : [];
      }),
    ];
    const left = placeBeside(spotAt, spotWidth, taken, GAP, [buy ? TITLE : GAP, width - GAP]);
    return left === null ? [] : [{ buy, left }];
  });
  const tag = nearest(labels, (spotAt ?? 0) - spotWidth / 2, ({ left }) => left);

  const hovered = hover === null ? null : x(hover);
  return (
    <section
      aria-label="Strikes"
      className={cx("relative border-t border-line", !desk.health && "opacity-65")}
    >
      <span className="pointer-events-none absolute top-1.5 left-3 z-1 text-sm font-semibold">
        Strikes
        {desk.marketError && strikes.length > 0 && (
          <span className="font-normal text-neg"> {desk.marketError}</span>
        )}
      </span>
      <div
        ref={line}
        className="relative h-24 cursor-grab touch-none overflow-hidden select-none focus-visible:-outline-offset-2 active:cursor-grabbing"
        role="group"
        aria-label="Strike line"
        tabIndex={0}
        onPointerDown={down}
        onPointerMove={move}
        onPointerUp={up}
        onPointerCancel={(event) => event.pointerId === drag.current?.pointer && release()}
        onPointerLeave={() => setHover(null)}
        onKeyDown={keydown}
      >
        <svg
          width="100%"
          height="100%"
          aria-hidden="true"
          data-more-left="true"
          data-more-right="true"
          className="absolute inset-0 fade-x"
        >
          {strikes.map((value) => {
            const at = x(value);
            if (at < -20 || at > width + 20) return null;
            const labelled = value % every === 0;
            return (
              <g key={value} data-tick transform={`translate(${at},0)`}>
                <path
                  d={labelled ? "M0 34v7M0 56v7" : "M0 37v4M0 56v4"}
                  className={labelled ? "stroke-secondary" : "stroke-disabled"}
                />
                {labelled && (
                  <text y="52" textAnchor="middle" className="fill-secondary text-xs">
                    {strike(value)}
                  </text>
                )}
              </g>
            );
          })}
        </svg>
        {strikes.length === 0 && (
          <p className="absolute inset-x-0 top-9 text-center text-muted">
            {desk.marketError ??
              (!desk.health
                ? UNKNOWN
                : desk.marketLoading || !desk.activeExpiry
                  ? "Loading strikes…"
                  : "No listed strikes.")}
          </p>
        )}
        {spotAt !== null && spotAt >= 0 && spotAt <= width && (
          <>
            <span
              data-spot={LIGHTS[desk.feed]}
              className={cx(
                "pointer-events-none absolute top-[30px] flex h-9 w-8 -translate-x-1/2 justify-center",
                toneText[LIGHTS[desk.feed]],
              )}
              style={{ left: spotAt }}
            >
              <span className="absolute inset-0 bg-linear-to-r from-transparent via-current to-transparent opacity-30" />
              <span className="absolute inset-y-0 w-0.5 rounded-full bg-current" />
            </span>
            {tag && (tag.left > spotAt || tag.left + spotWidth < spotAt) && (
              // Ties a label that had to step aside to the line it names.
              <span
                className={cx(
                  "pointer-events-none absolute h-px bg-current",
                  toneText[LIGHTS[desk.feed]],
                  tag.buy ? "top-[30px]" : "top-[65px]",
                )}
                style={
                  tag.left > spotAt
                    ? { left: spotAt, width: tag.left + spotWidth / 2 - spotAt }
                    : { left: tag.left + spotWidth / 2, width: spotAt - tag.left - spotWidth / 2 }
                }
              />
            )}
            {tag && (
              <span
                data-spot-label
                data-side={tag.buy ? "above" : "below"}
                className={cx(
                  "pointer-events-none absolute z-1 flex h-5 items-center justify-center gap-1.5 rounded-full border border-current bg-surface text-xs font-semibold whitespace-nowrap",
                  toneText[LIGHTS[desk.feed]],
                  tag.buy ? "top-2.5" : "top-[66px]",
                )}
                style={{ left: tag.left, width: spotWidth }}
              >
                <span className="relative size-2 rounded-full bg-current">
                  {desk.feed === "live" && (
                    <span className="absolute inset-0 rounded-full bg-current opacity-60 motion-safe:animate-ping" />
                  )}
                </span>
                <span className="text-ink">{spotText}</span>
              </span>
            )}
          </>
        )}
        {hovered !== null && (
          <span
            className="pointer-events-none absolute top-[33px] z-1 h-[31px] w-px bg-accent"
            style={{ left: hovered }}
          >
            <span className="absolute top-2 -translate-x-1/2 rounded-sm bg-selected px-1 text-xs font-semibold text-accent">
              {strike(hover!)}
            </span>
          </span>
        )}
        {ghosts.map((ghost) => (
          <span
            key={ghost.symbol}
            data-held={ghost.symbol}
            data-side={ghost.long ? "above" : "below"}
            title="Held by this position"
            className={cx(
              "pointer-events-none absolute flex h-5 items-center justify-center rounded-full border border-dashed border-current bg-surface text-xs font-semibold whitespace-nowrap",
              ghost.right === "call" ? "text-call" : "text-put",
              ghost.long ? "top-2.5" : "top-[66px]",
            )}
            style={{ left: ghostLefts.get(ghost.symbol)!, width: ghost.width }}
          >
            <span className="sr-only">Holds {ghost.long ? "long" : "short"} </span>
            {ghost.text}
            <span
              className={cx("absolute inset-x-2 h-0.5 rounded-full bg-expiry", expiryColor(ghost.color), ghost.long ? "-top-1" : "-bottom-1")}
            />
          </span>
        ))}
        {chips.filter(inView).map((chip) => {
          const { date, className, label } = describe(chip);
          const { doubt } = chip;
          const left = lefts.get(chip.leg.id)!;
          return (
            <button
              key={chip.leg.id}
              data-chip
              data-leg={chip.leg.id}
              data-side={chip.buy ? "above" : "below"}
              className={cx(className, "h-5 text-sm", chip.buy ? "top-2.5" : "top-[66px]")}
              style={{ left, width: chip.width }}
              aria-label={label}
              aria-haspopup="menu"
              title={doubt ?? (chip.order ? `Order ${chip.order}` : undefined)}
              // A pointer click is handled on release; this is the keyboard's.
              onClick={(event) => event.detail === 0 && openLeg(chip.leg.id, event.currentTarget)}
            >
              <span
                className={cx(
                  "absolute -right-2 rounded-sm bg-expiry px-1 text-2xs font-bold text-on-expiry",
                  chip.buy ? "-top-2" : "-bottom-2",
                )}
              >
                {date}
              </span>
              {chip.text}
              {doubt && (
                <span className="flex size-3 items-center justify-center rounded-full bg-on-chip text-2xs font-bold text-put">
                  !
                </span>
              )}
              <span
                className={cx(
                  "absolute -z-1 size-2.5 -translate-x-1/2 rotate-45 bg-inherit",
                  chip.buy ? "-bottom-0.5" : "-top-0.5",
                )}
                style={{ left: Math.max(8, Math.min(chip.at - left, chip.width - 8)) }}
              />
            </button>
          );
        })}
        {pins.map(({ chip, before, left }) => {
          const { className, label } = describe(chip);
          return (
            <button
              key={chip.leg.id}
              data-chip
              data-side={chip.buy ? "above" : "below"}
              className={cx(
                className,
                "h-[18px] cursor-pointer text-2xs",
                chip.buy ? "top-6" : "top-[66px]",
              )}
              style={{ left, width: PIN }}
              aria-label={`Show ${label}`}
              onPointerDown={(event) => event.stopPropagation()}
              onPointerUp={(event) => event.stopPropagation()}
              onClick={() => {
                scrollTo(chip.leg.contract.strike);
                // This button is about to go.
                line.current?.focus({ preventScroll: true });
              }}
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
