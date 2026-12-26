import { useLayoutEffect, useRef, useState } from "react";

import { isBuy, type Desk } from "../desk";
import { grouped, known, legTitle, price } from "../format";
import { IconButton } from "../ui/Button";
import { Menu, MenuItem, MenuTitle, type Anchor } from "../ui/Menu";
import { ExpirationStrip } from "./Expirations";

export function LegMenu({
  desk,
  index,
  anchor,
  onClose,
}: {
  desk: Desk;
  index: number;
  anchor: Anchor;
  onClose: (press?: Event) => void;
}) {
  const [calendar, showCalendar] = useState(false);
  const change = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (calendar) (change.current?.querySelector<HTMLButtonElement>('[aria-pressed="true"]')
      ?? change.current?.querySelector<HTMLButtonElement>("button"))?.focus({ preventScroll: true });
  }, [calendar]);
  const leg = desk.legs[index]!;
  const buy = isBuy(leg.order.instruction);
  const quote = desk.quote(leg.order.symbol);
  const bid = quote?.bid ?? null;
  const ask = quote?.ask ?? null;
  const other = leg.contract.right === "call" ? "put" : "call";
  const name = legTitle(leg.contract);
  /** A greek of one contract, signed for the side held. */
  const greek = (value: number | null | undefined, decimals: number) =>
    known(value, (v) => grouped(buy ? v : -v, decimals));
  const count = (value: number | null | undefined) => known(value, (v) => grouped(v, 0));
  const choose = (act: () => void) => () => {
    onClose();
    act();
  };
  const stats: [string, string][] = [
    ["Bid", known(bid, price)],
    ["Ask", known(ask, price)],
    ["Volume", count(quote?.volume)],
    ["OI", count(quote?.openInterest)],
    ["IV", known(quote?.impliedVolatility, (v) => `${(v * 100).toFixed(1)}%`)],
    ["Delta", greek(quote?.delta, 3)],
    ["Theta", greek(quote?.theta, 2)],
    ["Gamma", greek(quote?.gamma, 4)],
    ["Vega", greek(quote?.vega, 2)],
    ["Rho", greek(quote?.rho, 3)],
  ];
  return (
    <Menu anchor={anchor} label={name} onClose={onClose}>
      <MenuTitle>{name}</MenuTitle>
      <div className="grid grid-cols-2 divide-x divide-line border-b border-line text-center *:flex *:flex-col *:items-center *:gap-1 *:py-2">
        <div>
          <span className="text-muted">Quantity</span>
          <span className="flex items-center gap-1.5">
            <IconButton
              role="menuitem"
              icon="minus"
              label="Fewer contracts"
              className="bg-raised"
              disabled={leg.order.quantity <= 1}
              onClick={() => desk.setLegQuantity(index, leg.order.quantity - 1)}
            />
            <output aria-label="Quantity" className="min-w-7 text-lg font-semibold">
              {`${buy ? "" : "−"}${leg.order.quantity}`}
            </output>
            <IconButton
              role="menuitem"
              icon="plus"
              label="More contracts"
              className="bg-raised"
              onClick={() => desk.setLegQuantity(index, leg.order.quantity + 1)}
            />
          </span>
        </div>
        <div>
          <span className="text-muted">Price</span>
          <span className="text-lg font-semibold">{known(quote?.mark, price)}</span>
        </div>
      </div>
      <dl className="grid grid-cols-2 gap-x-4 gap-y-0.5 px-3 py-2">
        {stats.map(([label, value]) => (
          <div key={label} className="flex justify-between gap-1.5">
            <dt className="text-muted">{label}</dt>
            <dd className="font-semibold">{value}</dd>
          </div>
        ))}
      </dl>
      <MenuItem
        icon="swap"
        disabled={!desk.otherRight(index)}
        onClick={choose(() => desk.switchRight(index))}
      >
        Switch to {other === "call" ? "Call" : "Put"}
      </MenuItem>
      <MenuItem icon="side" onClick={choose(() => desk.flipSide(index))}>
        Switch to {buy ? "Sell" : "Buy"}
      </MenuItem>
      <MenuItem icon="swap" onClick={choose(() => desk.flipLegAction(index))}>
        {leg.order.instruction.endsWith("Open") ? "Change to close" : "Change to open"}
      </MenuItem>
      <MenuItem icon="calendar" aria-expanded={calendar} onClick={() => showCalendar(!calendar)}>
        Change expiration
      </MenuItem>
      {calendar && (
        <div ref={change} className="min-w-0 border-t border-line py-2">
          {desk.expirations ? (
            <ExpirationStrip
              desk={desk}
              expirations={desk.expirations}
              selected={leg.contract.expiration.key}
              onSelect={(key) => {
                desk.selectLegExpiry(index, key);
                onClose();
              }}
              inMenu
            />
          ) : (
            <p role="status" className="px-3 text-muted">{desk.marketError ?? "Loading expirations…"}</p>
          )}
        </div>
      )}
      <MenuItem
        icon={leg.excluded ? "eye" : "eyeOff"}
        onClick={choose(() => desk.toggleExcluded(index))}
      >
        {leg.excluded ? "Include" : "Exclude"}
      </MenuItem>
      {desk.orders.filter((order) => order !== desk.order).map((order) => (
        <MenuItem key={order.id} icon="orders" onClick={choose(() => desk.moveLeg(index, order))}>
          Move to order {desk.orderNumber(order)}
        </MenuItem>
      ))}
      {desk.legs.length > 1 && !desk.ordersFull && (
        <MenuItem icon="orders" onClick={choose(() => desk.moveLeg(index, null))}>
          Move to a new order
        </MenuItem>
      )}
      <MenuItem icon="close" onClick={choose(() => desk.removeLeg(index))}>
        Remove
      </MenuItem>
    </Menu>
  );
}
