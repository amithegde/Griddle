// What an order's fields read as. The host decides what they mean.
import type { OrderRole, OrderSummary, StrategyType, TrackedPosition } from "./api.gen";
import { effectName, limitPrice, tifName, title } from "./format";
import type { Pick } from "./strategies";
import type { Tone } from "./ui/tone";

export const ROLES = ["opening", "adjustment", "closing"] as const;

export const roleTones: Record<OrderRole, Tone> = {
  opening: "accent",
  adjustment: "info",
  closing: "secondary",
};

export const modeTone = (mode: "paper" | "live"): Tone => (mode === "live" ? "warn" : "info");

export const workingOrder = (order: OrderSummary): boolean =>
  order.cancelable || order.status === "working" || order.status === "queued" ||
  order.status === "accepted" || order.status === "new" || order.status === "pending" ||
  order.status === "pendingCancel" || order.status === "partiallyFilled" || order.status === "unknown";

export const terminalPosition = (position: TrackedPosition): boolean =>
  position.state === "closed" || position.state === "expired" || position.state === "unfilled";

export const stateTones: Record<TrackedPosition["state"], Tone> = {
  open: "pos",
  pending: "warn",
  unknown: "warn",
  closed: "muted",
  expired: "muted",
  unfilled: "muted",
};

export const canAssign = (order: OrderSummary): boolean =>
  !order.positionId && (order.tradeMode === "live" || order.status === "filled");

export function orderPhase(order: OrderSummary): string {
  if (order.status === "pendingCancel") return "Cancel requested";
  if (order.status === "partiallyFilled") return "Partially filled";
  return title(order.status ?? order.submissionState);
}

export const orderTone = (order: OrderSummary): Tone =>
  order.status === "filled"
    ? "pos"
    : order.status === "rejected" || order.submissionState === "rejected"
      ? "neg"
      : workingOrder(order) || order.submissionState === "unknown"
        ? "warn"
        : "muted";

/** `Limit 4.80 debit · GTC`. */
export function orderTerms(order: OrderSummary): string {
  const { ticket } = order;
  const duration = order.brokerDuration;
  const tif = duration === "GOOD_TILL_CANCEL" ? "GTC" : duration === "DAY" ? "Day"
    : duration ? duration.replaceAll("_", " ").toLowerCase() : tifName[ticket.timeInForce];
  const kind = order.brokerOrderType;
  if (ticket.execution === "stop") {
    return `Stop${ticket.stopPrice == null ? "" : ` ${limitPrice(ticket.stopPrice)}`} · ${tif}`;
  }
  const market = kind ? kind === "MARKET" : ticket.execution === "market";
  const premium = order.brokerPrice ?? (order.imported ? null : ticket.limit?.price);
  const effect = ticket.limit?.effect;
  const base = market ? "Market" : !kind || kind === "LIMIT" || kind.startsWith("NET_")
    ? "Limit" : title(kind.replaceAll("_", " ").toLowerCase());
  const type = !market && premium != null ? `${base} ${limitPrice(premium)}${effect ? ` ${effectName[effect].toLowerCase()}` : ""}` : base;
  return `${type} · ${tif}`;
}

const words = (name: string): string =>
  name.replaceAll("_", " ").replace(/([a-z])([A-Z])/g, "$1 $2").toLowerCase();

/** `Iron condor`. A single contract has no name of its own. */
export function shapeName(type: StrategyType | null): string | null {
  return type === null || type === "single" ? null : title(words(type));
}

export function spreadName(order: OrderSummary): string | null {
  const name = order.strategyType ?? order.schwabStrategyType;
  return !name || name === "single" || name === "NONE" ? null : words(name);
}

/** What the fill paid or received per unit, or what the limit asks. */
export function orderPrice(order: OrderSummary): { filled: boolean; text: string } | null {
  const filled = order.averageFillPrice !== null;
  const price = order.averageFillPrice ?? order.ticket.stopPrice ?? (order.imported ? order.brokerPrice : order.ticket.limit?.price);
  if (price == null) return null;
  const effect = (filled ? order.fillEffect : null) ?? order.ticket.limit?.effect;
  return { filled, text: `${effect ? `${effectName[effect]} ` : ""}${limitPrice(price)}` };
}

/** The host's closing orders of a position, with the contract of each leg. */
export function closingPicks({ contracts, closingOrders }: TrackedPosition): Pick[][] {
  return closingOrders.map((legs) =>
    legs.flatMap(({ symbol, instruction, quantity }) => {
      const contract = contracts?.find((held) => held.symbol === symbol)?.contract;
      return contract ? [{ contract, instruction, quantity }] : [];
    }),
  );
}
