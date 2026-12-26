import { isBuy, type Desk, type Leg, type OrderEntry } from "../desk";
import {
  contractName,
  easternTime,
  effectName,
  grouped,
  known,
  limitPrice,
  price,
  shortDate,
  strike,
  tifName,
} from "../format";
import { expiryColor } from "../expiry";
import { Badge } from "../ui/Badge";
import { Button, IconButton } from "../ui/Button";
import { cx } from "../ui/tone";

/** The draft's legs, grouped by order once there are several. */
export function DraftLegs({ desk }: { desk: Desk }) {
  if (desk.orders.length === 1) {
    return desk.legs.length === 0 ? (
      <p className="px-3 pb-3 text-muted">
        {desk.trade.positionId
          ? "Legs you add, close or roll make the position's next order."
          : "Add a leg from the strikes or the chain."}
      </p>
    ) : (
      <Rows desk={desk} />
    );
  }
  return (
    <div className="min-h-0 overflow-y-auto [scrollbar-width:thin]">
      {desk.orders.map((order) => (
        <OrderGroup key={order.id} desk={desk} order={order} />
      ))}
    </div>
  );
}

function Rows({ desk }: { desk: Desk }) {
  return (
    <ul className="min-h-0 overflow-y-auto [scrollbar-width:thin]">
      {desk.legs.map((leg, index) => (
        <LegRow key={leg.id} desk={desk} leg={leg} index={index} />
      ))}
    </ul>
  );
}

/** `2 × 4.80 credit · Day`, as far as it is known. */
function terms(order: OrderEntry): string {
  const limit = order.orderLimit;
  const at = order.orderExecution === "market"
    ? "market"
    : order.orderExecution === "stop" ? `stop ${order.stopPriceText || "–"}`
      : known(limit, ({ price: amount, effect }) => `${limitPrice(amount)} ${effectName[effect].toLowerCase()}`);
  return `${known(order.quantity, String)} × ${at} · ${tifName[order.timeInForce]}`;
}

/** One order. The current one has its legs open to changes, and the ticket below is its own. */
function OrderGroup({ desk, order }: { desk: Desk; order: OrderEntry }) {
  const name = `Order ${desk.orderNumber(order)}`;
  const current = order === desk.order;
  const today = easternTime(desk.now()).date;
  return (
    <section aria-label={name} aria-current={current} className="border-t border-line">
      <div className={cx("flex items-center gap-1 pr-2", current ? "bg-raised" : "hover:bg-hover")}>
        <button
          className="flex min-w-0 flex-1 items-center gap-2 py-1.5 pl-3 text-left focus-visible:-outline-offset-2"
          aria-pressed={current}
          title={current ? "New legs join this order" : "Edit this order"}
          disabled={desk.builderLocked}
          onClick={() => desk.selectOrder(order)}
        >
          <span className={cx("font-semibold", current && "text-accent")}>{name}</span>
          <span className="truncate text-sm text-muted">{order.legs.length > 0 && terms(order)}</span>
        </button>
        <IconButton
          icon="close"
          label={`Remove order ${desk.orderNumber(order)}`}
          disabled={desk.builderLocked}
          onClick={() => desk.removeOrder(order)}
        />
      </div>
      {current && order.legs.length > 0 && <Rows desk={desk} />}
      {current && order.legs.length === 0 && (
        <p className="px-3 py-2 text-sm text-muted">Legs you add next make this order.</p>
      )}
      {!current && (
        <ul className="px-3 pb-1.5">
          {order.legs.map((leg) => {
            const buy = isBuy(leg.order.instruction);
            const { right, expiration } = leg.contract;
            return (
              <li
                key={leg.id}
                className={cx("flex h-5 items-center gap-2 text-sm whitespace-nowrap", leg.excluded && "line-through opacity-45")}
              >
                <span className={cx("w-7 font-semibold", buy ? "text-pos" : "text-neg")}>
                  {buy ? "+" : "−"}{leg.order.quantity}
                </span>
                <span className="font-medium">
                  {strike(leg.contract.strike)}
                  <span className={right === "call" ? "text-call" : "text-put"}>{right === "call" ? "C" : "P"}</span>
                </span>
                <span className="text-xs text-muted">{shortDate(expiration.key.date, today)}</span>
                {leg.order.instruction.endsWith("Close") && <span className="text-xs text-secondary">Close</span>}
                <span className="ml-auto text-muted">{known(desk.quote(leg.order.symbol)?.mark, price)}</span>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}

function LegRow({ desk, leg, index }: { desk: Desk; leg: Leg; index: number }) {
  const locked = desk.builderLocked;
  const buy = isBuy(leg.order.instruction);
  const { date, settlement } = leg.contract.expiration.key;
  const color = desk.expiryIndex(leg.contract.expiration.key);
  const selected = desk.selectedLeg === index;
  const quote = desk.quote(leg.order.symbol);
  const faded = leg.excluded && "opacity-45";
  return (
    <li
      className={cx(
        "flex items-center gap-1 border-t border-line px-2 py-1.5 whitespace-nowrap",
        selected ? "bg-selected" : "hover:bg-hover",
      )}
      aria-current={selected}
      onClick={() => desk.selectLeg(selected ? null : index)}
    >
      <span
        className={cx("flex gap-1", faded)}
        onClick={(event) => event.stopPropagation()}
      >
        <Button
          variant={buy ? "pos" : "neg"}
          size="xs"
          aria-label={`Change side of leg ${index + 1}`}
          disabled={locked}
          onClick={() => desk.flipSide(index)}
        >
          {buy ? "+" : "−"}
        </Button>
        <Button
          variant="soft"
          size="xs"
          aria-label={`Quantity of leg ${index + 1}`}
          disabled={locked}
          onClick={() => desk.ask({ kind: "legQuantity", leg: leg.id })}
        >
          {leg.order.quantity}
        </Button>
      </span>
      <span className={cx("ml-1 flex min-w-0 flex-1 flex-col", faded)}>
        <span className="flex justify-between font-semibold">
          <span className={cx("flex items-center gap-1.5", leg.excluded && "line-through")}>
            {contractName(leg.contract)}
            {leg.order.instruction.endsWith("Close") && <Badge tone="secondary">Close</Badge>}
          </span>
          <span>{known(quote?.mark, price)}</span>
        </span>
        <span className="flex justify-between text-xs text-muted">
          <span
            className={cx(
              "font-semibold",
              color !== null && !selected && `text-expiry ${expiryColor(color)}`,
            )}
          >
            {shortDate(date, easternTime(desk.now()).date)}
            {settlement === "am" && " AM"}
          </span>
          <span>
            Δ {known(quote?.delta, (value) => grouped(buy ? value : -value, 2))} · IV{" "}
            {known(quote?.impliedVolatility, (value) => `${(value * 100).toFixed(1)}%`)}
          </span>
        </span>
      </span>
      <IconButton
        icon={leg.excluded ? "eyeOff" : "eye"}
        label={`${leg.excluded ? "Include" : "Exclude"} leg ${index + 1}`}
        aria-pressed={leg.excluded === true}
        disabled={locked}
        onClick={(event) => {
          event.stopPropagation();
          desk.toggleExcluded(index);
        }}
      />
      <IconButton
        icon="close"
        label={`Remove leg ${index + 1}`}
        disabled={locked}
        onClick={(event) => {
          event.stopPropagation();
          desk.removeLeg(index);
        }}
      />
    </li>
  );
}
