import type { PositionOrder } from "../api.gen";
import { isBuy, type Desk } from "../desk";
import { easternTime, instructionName, known, limitPrice, money, optionParts, price, shortDate, strike, title } from "../format";
import { orderPhase, orderTone, roleTones, shapeName, workingOrder } from "../orders";
import { Badge } from "../ui/Badge";
import { Button, IconButton } from "../ui/Button";
import { cx } from "../ui/tone";

/** Orders that neither filled nor can: they add nothing to the position. */
const counts = ({ order, filledUnits }: PositionOrder): boolean =>
  filledUnits !== 0 || workingOrder(order);

/** The position's orders, each a group of its legs, over the group of the new order. */
export function PositionLegs({ desk }: { desk: Desk }) {
  const orders = (desk.position?.orders ?? [])
    .filter(counts)
    .sort((a, b) => (a.order.enteredAt ?? 0) - (b.order.enteredAt ?? 0));
  const unclear = desk.position?.contracts === null;
  if (orders.length === 0) {
    return <p className="border-t border-line px-3 py-2 text-sm text-muted">No orders yet. The first one opens the position.</p>;
  }
  return <>
    {unclear && <p className="border-t border-line px-3 py-2 text-sm text-warn">
      Some fills are unresolved, so what this position holds is unknown. A leg added here opens contracts.
    </p>}
    {orders.map((entry) => <OrderGroup key={entry.order.orderId} desk={desk} entry={entry} />)}
  </>;
}

function OrderGroup({ desk, entry }: { desk: Desk; entry: PositionOrder }) {
  const { order, role, closingLegs, netDebitCents: cash } = entry;
  const { ticket } = order;
  const today = easternTime(desk.now()).date;
  const later = desk.rollDate(closingLegs);
  const locked = desk.builderLocked || !desk.health;
  const shape = shapeName(order.strategyType);
  return <section aria-label={`${title(role)} order`} data-order={order.orderId} className="border-t border-line">
    <div className="flex items-center gap-1.5 px-2 pt-1.5">
      <Badge tone={roleTones[role]}>{title(role)}</Badge>
      <span className="min-w-0 flex-1 truncate text-sm text-secondary" title={shape ?? undefined}>
        {ticket.quantity > 1 && `${ticket.quantity} × `}{shape}
      </span>
      {order.status === "filled"
        ? <span className="text-sm font-semibold">{known(cash, (cents) => `${money(Math.abs(cents))} ${cents < 0 ? "credit" : "debit"}`)}</span>
        : <Badge tone={orderTone(order)}>{orderPhase(order)}</Badge>}
    </div>
    <ul className="px-2 py-1">
      {ticket.legs.map((leg, index) => {
        const option = optionParts(leg.symbol);
        const closing = closingLegs.find((each) => each.symbol === leg.symbol);
        const [short, full] = instructionName[leg.instruction];
        const paid = entry.legPrices[index];
        const over = role !== "closing" && !closing;
        const mark = desk.quote(leg.symbol)?.mark;
        return <li key={`${leg.symbol} ${leg.instruction}`} title={leg.symbol} className="flex h-6 items-center gap-1.5 whitespace-nowrap">
          <span title={full} className={cx("w-14 text-xs font-semibold", isBuy(leg.instruction) ? "text-pos" : "text-neg")}>
            {short} {leg.quantity * ticket.quantity}
          </span>
          <span className={cx("min-w-0 flex-1 truncate font-medium", over && "text-muted")}>
            {option ? <>
              {strike(option.strike)}<span className={option.right === "call" ? "text-call" : "text-put"}>{option.right === "call" ? "C" : "P"}</span>{" "}
              <span className="text-xs text-muted">{shortDate(option.date, today)}</span>
            </> : leg.symbol}
          </span>
          <span className="text-sm text-muted" title={paid?.estimated ? "The mark at review, then the mark now" : "The fill, then the mark now"}>
            {known(paid?.price, (value) => `${paid?.estimated ? "~" : ""}${limitPrice(value)}`)}
            {closing && mark != null && <> → <span className="text-ink">{price(mark)}</span></>}
          </span>
          {closing
            ? <IconButton icon="minus" label={`Close ${option ? `${strike(option.strike)} ${option.right}` : leg.symbol}`} disabled={locked}
              onClick={() => desk.addClosing(order.orderId, [closing])} />
            : <span className="w-6" />}
        </li>;
      })}
    </ul>
    {(closingLegs.length > 0 || order.cancelable) && <div className="flex gap-1.5 px-2 pb-2">
      {closingLegs.length > 0 && <>
        <Button variant="soft" size="xs" disabled={locked} title="Add legs that close what is still held of this order"
          onClick={() => desk.addClosing(order.orderId, closingLegs)}>Close</Button>
        {closingLegs.length <= 2 && <Button variant="soft" size="xs" disabled={locked || desk.rolling}
          title="Close these legs and open the same strikes at a later expiration: the one picked above, or else the next"
          onClick={() => void desk.roll(order.orderId, later)}>
          {later ? `Roll to ${shortDate(later, today)}` : "Roll to next"}
        </Button>}
      </>}
      {order.cancelable && <Button variant="soft" size="xs" disabled={!desk.canCancel(order)}
        onClick={() => desk.ask({ kind: "cancel", orderId: order.orderId, order })}>Cancel order</Button>}
    </div>}
  </section>;
}
