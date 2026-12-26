import type { ReactNode } from "react";

import type { OrderSummary } from "../api.gen";
import { effectName, instructionName, known, limitPrice, optionLabel, tifName, time, title, UNKNOWN } from "../format";
import { Badge } from "../ui/Badge";
import type { Tone } from "../ui/tone";

export const workingOrder = (order: OrderSummary): boolean =>
  order.cancelable || order.status === "working" || order.status === "queued" ||
  order.status === "accepted" || order.status === "new" || order.status === "pending" ||
  order.status === "pendingCancel" || order.status === "partiallyFilled" || order.status === "unknown";

const phase = (order: OrderSummary): string => {
  if (order.status === "pendingCancel") return "Cancel requested";
  if (order.status === "partiallyFilled") return "Partially filled";
  return title(order.status ?? order.submissionState);
};

const statusTone = (order: OrderSummary): Tone => order.status === "filled" ? "pos"
  : order.status === "rejected" || order.submissionState === "rejected" ? "neg"
  : workingOrder(order) || order.submissionState === "unknown" ? "warn" : "muted";

export function orderTerms(order: OrderSummary): string {
  const { ticket } = order;
  const duration = order.brokerDuration;
  const tif = duration === "GOOD_TILL_CANCEL" ? "GTC" : duration === "DAY" ? "Day"
    : duration ? duration.replaceAll("_", " ").toLowerCase() : tifName[ticket.timeInForce];
  const kind = order.brokerOrderType;
  const market = kind ? kind === "MARKET" : ticket.execution === "market";
  const premium = order.brokerPrice ?? (order.imported ? null : ticket.limit?.price);
  const effect = ticket.limit?.effect;
  const base = market ? "Market" : !kind || kind === "LIMIT" || kind.startsWith("NET_")
    ? "Limit" : title(kind.replaceAll("_", " ").toLowerCase());
  const type = !market && premium != null ? `${base} ${limitPrice(premium)}${effect ? ` ${effectName[effect].toLowerCase()}` : ""}` : base;
  return `${type} · ${tif}`;
}

function spreadName(order: OrderSummary): string | null {
  const name = order.strategyType ?? order.schwabStrategyType;
  if (!name || name === "single" || name === "NONE") return null;
  return name.replaceAll("_", " ").replace(/([a-z])([A-Z])/g, "$1 $2").toLowerCase();
}

/** The compact summary stays useful with details collapsed. */
export function OrderRow({ order, context, actions, role }: {
  order: OrderSummary;
  context?: ReactNode;
  actions?: ReactNode;
  role?: string | null;
}) {
  const { ticket } = order;
  const spread = spreadName(order);
  const single = ticket.legs.length === 1 ? ticket.legs[0] : undefined;
  const count = order.filledQuantity;
  const incomplete = count !== null && count !== ticket.quantity;
  return <div className="border-t border-line px-3 py-2.5">
    <div className="flex flex-wrap items-start justify-between gap-x-4 gap-y-2">
      <div className="min-w-0 flex-1 basis-64">
        <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
          <Badge tone={statusTone(order)} title={order.rawStatus ?? undefined}>{phase(order)}</Badge>
          <strong className="text-base">{single ? optionLabel(single.symbol) : `${ticket.symbol}${spread ? ` ${spread}` : ""}`}</strong>
          <Badge tone={order.tradeMode === "live" ? "warn" : "info"}>{title(order.tradeMode)}</Badge>
          {role && <span className="text-xs text-secondary">{title(role)}</span>}
        </div>
        <div className="mt-1 flex flex-wrap items-baseline gap-x-3 gap-y-0.5 text-sm">
          <span className="font-medium">{orderTerms(order)}</span>
          <span className="text-secondary">{single ? instructionName[single.instruction][0] + " " : ""}{ticket.quantity} {ticket.quantity === 1 ? "unit" : "units"}</span>
          <span className="text-muted">{known(count, String)} of {ticket.quantity} filled</span>
          {(count !== null && count > 0) && <span className="text-secondary">Avg {known(order.averageFillPrice, limitPrice)}</span>}
        </div>
        <div className="mt-0.5 flex flex-wrap items-center gap-x-3 gap-y-0.5 text-xs text-muted">
          <span>{time(order.enteredAt)}</span>{context}
        </div>
      </div>
      {actions && <div className="flex flex-wrap items-center gap-1.5">{actions}</div>}
    </div>
    {order.statusMessage && <p className="mt-1.5 break-words text-sm text-secondary">{order.statusMessage}</p>}
    {order.imported && workingOrder(order) && <p className="mt-1 text-xs text-muted">Manage this order at Schwab.</p>}
    <details className="mt-1.5 text-xs text-secondary">
      <summary className="w-fit cursor-pointer rounded px-1 py-0.5 text-muted hover:text-ink">Order details</summary>
      <div className="mt-1 grid gap-1 border-l border-line pl-3">
        {ticket.legs.map((leg) => <p key={`${leg.symbol} ${leg.instruction}`} title={leg.symbol}>
          {instructionName[leg.instruction][1]} {leg.quantity * ticket.quantity} · {optionLabel(leg.symbol)}
        </p>)}
        {incomplete && <p>Remaining {order.remainingQuantity ?? UNKNOWN}</p>}
        <p className="wrap-anywhere text-muted">{order.orderId}{order.brokerOrderId && ` · Schwab ${order.brokerOrderId}`}</p>
      </div>
    </details>
  </div>;
}
