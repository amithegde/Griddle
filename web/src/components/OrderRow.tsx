import { useState, type ReactNode } from "react";

import type { OrderRole, OrderSummary, PositionOrder } from "../api.gen";
import { isBuy } from "../desk";
import {
  easternTime,
  instructionName,
  known,
  limitPrice,
  money,
  optionLabel,
  optionParts,
  shortDate,
  strike,
  symbolName,
  time,
  timeUntil,
  title,
  UNKNOWN,
} from "../format";
import {
  modeTone,
  orderPhase,
  orderPrice,
  orderTerms,
  orderTone,
  roleTones,
  spreadName,
  workingOrder,
} from "../orders";
import { Badge } from "../ui/Badge";
import { IconButton } from "../ui/Button";
import { Copy } from "../ui/Copy";
import { Facts, Metric, type Fact } from "../ui/Figures";
import { Cell, Table } from "../ui/Table";
import { cx } from "../ui/tone";

/** An order in one line, with its legs and identifiers when it is open. */
export function OrderRow({ order, detail, role, context, actions, now, startsOpen = false }: {
  order: OrderSummary;
  /** What the position adds: the fill's cash, and prices per leg. */
  detail?: PositionOrder;
  role?: OrderRole | null;
  context?: ReactNode;
  actions?: ReactNode;
  now: number;
  startsOpen?: boolean;
}) {
  const [open, setOpen] = useState(startsOpen);
  const { ticket } = order;
  const spread = spreadName(order);
  const single = ticket.legs.length === 1 ? ticket.legs[0] : undefined;
  const count = order.filledQuantity;
  const price = orderPrice(order);
  const cash = detail?.netDebitCents ?? null;
  return <article data-order={order.orderId} className="border-t border-line">
    <div className="flex flex-wrap items-center gap-x-4 gap-y-2 py-2 pr-3 pl-1.5">
      <div className="flex min-w-0 flex-1 basis-80 items-center gap-1.5">
        <IconButton icon="right" label="Order details" aria-expanded={open}
          className="transition-transform motion-reduce:transition-none aria-expanded:rotate-90" onClick={() => setOpen(!open)} />
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
            {role && <Badge tone={roleTones[role]}>{title(role)}</Badge>}
            <strong className="font-semibold">{single ? optionLabel(single.symbol) : `${symbolName(ticket.symbol)}${spread ? ` ${spread}` : ""}`}</strong>
            <Badge tone={orderTone(order)} title={order.rawStatus ?? undefined}>{orderPhase(order)}</Badge>
            <Badge tone={modeTone(order.tradeMode)}>{title(order.tradeMode)}</Badge>
          </div>
          <div className="mt-0.5 flex flex-wrap items-baseline gap-x-3 gap-y-0.5 text-sm text-muted">
            <span className="text-secondary">{orderTerms(order)}</span>
            <span>{known(count, String)} of {ticket.quantity} filled</span>
            <span>{time(order.enteredAt)}</span>
            {context}
          </div>
        </div>
      </div>
      <dl className="flex gap-6">
        <Metric name={price?.filled ? "Fill per unit" : ticket.execution === "stop" ? "Stop price" : "Limit per unit"} value={price?.text ?? UNKNOWN} className="w-28" />
        <Metric name="Total" value={known(cash, (cents) => money(Math.abs(cents)))}
          note={cash === null || cash === 0 ? undefined : cash > 0 ? "paid" : "received"} className="w-20" />
      </dl>
      {actions && <div className="flex flex-wrap items-center justify-end gap-1.5 @4xl:min-w-44">{actions}</div>}
    </div>
    {order.statusMessage && <p className="wrap-anywhere px-9 pb-2 text-sm text-secondary">{order.statusMessage}</p>}
    {order.imported && workingOrder(order) && <p className="px-9 pb-2 text-xs text-muted">Manage this order at Schwab.</p>}
    {open && <OrderDetails order={order} detail={detail} now={now} />}
  </article>;
}

const LEG_COLUMNS = [
  { name: "Action" },
  { name: "Contracts", end: true },
  { name: "Strike", end: true },
  { name: "Type" },
  { name: "Expiration" },
  { name: "Price", end: true },
];

function OrderDetails({ order, detail, now }: { order: OrderSummary; detail?: PositionOrder; now: number }) {
  const { ticket } = order;
  const today = easternTime(now).date;
  const count = order.filledQuantity;
  const filledAt = detail?.filledAt ?? null;
  const estimated = detail?.legPrices.some((leg) => leg.estimated && leg.price !== null) ?? false;
  const facts: Fact[] = [
    ["Submitted", time(order.enteredAt)],
    ...(filledAt === null ? [] : [["Filled",
      `${time(filledAt)}${order.enteredAt !== null && filledAt - order.enteredAt >= 60_000
        ? ` · in ${timeUntil(order.enteredAt, filledAt)}` : ""}`] satisfies Fact]),
    ...(count !== null && count !== ticket.quantity
      ? [["Remaining", known(order.remainingQuantity, String)] satisfies Fact] : []),
    ...(order.midpoint === null ? [] : [["Mid at submission", limitPrice(order.midpoint)] satisfies Fact]),
    ["Order ID", <Copy key="order" name="order ID" value={order.orderId} />],
    ...(order.brokerOrderId ? [["Schwab ID",
      <Copy key="broker" name="Schwab order ID" value={order.brokerOrderId} />] satisfies Fact] : []),
  ];
  return <div className="mx-3 mb-3 ml-9 grid border border-line @4xl:grid-cols-[minmax(0,1fr)_300px]">
    <div className="min-w-0">
      <Table label="Order legs" columns={LEG_COLUMNS}>
        {ticket.legs.map((leg, index) => {
          const option = optionParts(leg.symbol);
          const price = detail?.legPrices[index];
          const [short, full] = instructionName[leg.instruction];
          return <tr key={`${leg.symbol} ${leg.instruction}`} title={leg.symbol}>
            <Cell><Badge tone={isBuy(leg.instruction) ? "pos" : "neg"} title={full}>{short}</Badge></Cell>
            <Cell end>{leg.quantity * ticket.quantity}</Cell>
            <Cell end className="font-semibold">{option ? strike(option.strike) : leg.symbol}</Cell>
            <Cell className={cx("font-medium", option && (option.right === "call" ? "text-call" : "text-put"))}>
              {option ? title(option.right) : UNKNOWN}
            </Cell>
            <Cell>{option ? shortDate(option.date, today) : UNKNOWN}</Cell>
            <Cell end title={price?.estimated ? "The mark at review, not an execution" : undefined}>
              {known(price?.price, (value) => `${price?.estimated ? "~" : ""}${limitPrice(value)}`)}
            </Cell>
          </tr>;
        })}
      </Table>
      {estimated && <p className="border-t border-line px-3 py-1 text-xs text-muted">~ is the leg's mark when the order was reviewed. The fill is for the whole order.</p>}
    </div>
    <div className="border-t border-line p-3 text-sm @4xl:border-t-0 @4xl:border-l"><Facts facts={facts} /></div>
  </div>;
}
