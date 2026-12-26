import type {
  BatchOrder,
  BatchPreviewResponse,
  OrderPreviewResponse,
  OrderSummary,
} from "../api.gen";
import { isBuy, isOpen, isRefused, isUncertain, type Desk } from "../desk";
import {
  bound,
  effectName,
  instructionName,
  known,
  legTitle,
  limitPrice,
  money,
  symbolName,
  tifName,
  title,
  UNKNOWN,
} from "../format";
import { orderTerms, orderTone } from "../orders";
import { builderHref } from "../pages";
import { Badge } from "../ui/Badge";
import { Button, ButtonLink } from "../ui/Button";
import { Callout } from "../ui/Callout";
import { Facts, type Fact } from "../ui/Figures";

/** The ticket's scrolling part, with room for focus outlines at the edges. */
export const BODY = "-mx-1 flex min-h-0 flex-1 flex-col gap-2.5 overflow-y-auto px-1 py-1";

const mostly = (cents: number | null | undefined): string => ((cents ?? 0) < 0 ? "credit" : "debit");

/** A review only shows contracts that are in the builder. */
function legName(desk: Desk, symbol: string): string {
  const leg = desk.allLegs.find((each) => each.order.symbol === symbol);
  return leg ? legTitle(leg.contract) : symbol;
}

function Legs({ desk, preview }: { desk: Desk; preview: OrderPreviewResponse }) {
  return (
    <div className="flex flex-col gap-1 rounded-md bg-raised px-2.5 py-2">
      {preview.ticket.legs.map((leg) => {
        const [short, full] = instructionName[leg.instruction];
        return (
          <p key={`${leg.symbol} ${leg.instruction}`} title={leg.symbol} className="flex items-center gap-2">
            <Badge tone={isBuy(leg.instruction) ? "pos" : "neg"} title={full}>
              {short}
            </Badge>
            <span>
              {leg.quantity} · {legName(desk, leg.symbol)}
            </span>
          </p>
        );
      })}
    </div>
  );
}

function Warnings({ name, warnings }: { name: string; warnings: string[] }) {
  if (warnings.length === 0) return null;
  return (
    <Callout tone="warn" role="alert">
      <strong className="font-semibold">{name}</strong>
      {warnings.map((warning) => (
        <p key={warning}>{warning}</p>
      ))}
    </Callout>
  );
}

/** Submit sits away from where Review was, so a double click cannot send. */
function Actions({ desk, submit, reason }: { desk: Desk; submit: string; reason: string | null }) {
  return (
    <>
      {reason && <Callout tone="warn" role="alert">{reason}</Callout>}
      <div className="flex gap-2">
        <Button size="lg" onClick={() => desk.invalidateReview("Review closed.")}>
          Back
        </Button>
        <Button
          variant="primary"
          size="lg"
          className="flex-1"
          disabled={reason !== null}
          onClick={() => desk.submit()}
        >
          {submit}
        </Button>
      </div>
    </>
  );
}

/** Where the orders go: the position they join, or how they get one. */
function placement(desk: Desk, { trade }: OrderPreviewResponse, several: boolean): Fact[] {
  const { positionId, strategyId, mode } = trade;
  const created = several || mode === "paper";
  return [
    ["Position", desk.position?.name ?? positionId ?? (created ? "Create on submit" : "Assign from Orders")],
    ...(positionId ? [] : [["Strategy", strategyId ?? "Unassigned"] satisfies Fact]),
  ];
}

/** The terms of one order that differ between the orders of a trade. */
function orderFacts(preview: OrderPreviewResponse): Fact[] {
  const { ticket } = preview;
  const atMarket = ticket.execution === "market";
  if (ticket.execution === "stop") return [
    ["Order type", "Stop loss"],
    ["Contracts", String(ticket.quantity)],
    ["Stop price", known(ticket.stopPrice, (price) => `${limitPrice(price)} points`)],
    ["Time in force", tifName[ticket.timeInForce]],
  ];
  const reference = atMarket ? preview.marketEstimate : ticket.limit;
  return [
    ["Schwab spread", preview.schwabStrategyType ?? UNKNOWN],
    ["Strategy units", String(ticket.quantity)],
    ["Order type", atMarket ? "Market" : "Limit"],
    [
      atMarket ? "Estimated price per spread" : "Limit per spread",
      reference ? `${limitPrice(reference.price)} points ${effectName[reference.effect]}` : UNKNOWN,
    ],
    ["Time in force", tifName[ticket.timeInForce]],
    [
      `${atMarket ? "Estimated net" : "Net"} ${mostly(preview.netDebitCents)}`,
      known(preview.netDebitCents, (cents) => money(Math.abs(cents))),
    ],
    ["Fees", known(preview.feesCents, money)],
    ["Buying power", known(preview.buyingPowerChangeCents, money)],
  ];
}

export function Review({ desk, preview }: { desk: Desk; preview: OrderPreviewResponse }) {
  const atMarket = preview.ticket.execution === "market";
  const live = preview.trade.mode === "live";
  const blocked = desk.submitBlockedReason;
  return (
    <div className={BODY}>
      {!blocked && <Callout tone={live ? "warn" : "info"}>
        {live
          ? preview.accountLastFour
            ? `Submitting this order sends it to the Schwab account ending in ${preview.accountLastFour}.`
            : "Submitting this order sends it to Schwab."
          : atMarket
            ? "Submitting books a simulated fill at the reviewed market estimate."
            : "Submitting books a simulated fill at the reviewed limit."}
      </Callout>}
      <Warnings name="Order warnings" warnings={preview.warnings} />
      <Actions desk={desk} reason={blocked} submit={live ? "Submit live order" : "Submit order"} />
      <Legs desk={desk} preview={preview} />
      <Facts
        facts={[
          ["Trade mode", title(preview.trade.mode)],
          ...(blocked && preview.accountLastFour ? [["Schwab account", `Ending in ${preview.accountLastFour}`] satisfies Fact] : []),
          ["Order role", preview.trade.role ? title(preview.trade.role) : "Assign later"],
          ...placement(desk, preview, false),
          ["Symbol", symbolName(preview.ticket.symbol)],
          ...orderFacts(preview),
          ["Max loss", known(preview.maxLoss, bound)],
          ["Max profit", known(preview.maxProfit, bound)],
        ]}
      />
      {preview.estimated && <span className="text-xs text-muted">Modeled risk</span>}
    </div>
  );
}

/** Several orders that go out as one trade: the trade first, then each order. */
export function BatchReview({ desk, preview }: { desk: Desk; preview: BatchPreviewResponse }) {
  const { orders } = preview;
  const [first] = orders;
  if (!first) return null;
  const live = first.trade.mode === "live";
  const count = orders.length;
  const blocked = desk.submitBlockedReason;
  return (
    <div className={BODY}>
      {!blocked && <Callout tone={live ? "warn" : "info"}>
        {live
          ? `Submitting sends ${count} orders to ${first.accountLastFour ? `the Schwab account ending in ${first.accountLastFour}` : "Schwab"}, one after another. Each fills on its own, and the rest are held back if one is not accepted.`
          : `Submitting books ${count} simulated fills together, at the reviewed prices.`}
      </Callout>}
      <Warnings name="Trade warnings" warnings={preview.warnings} />
      <Actions desk={desk} reason={blocked} submit={live ? `Submit ${count} live orders` : `Submit ${count} orders`} />
      <Facts
        label="All orders"
        facts={[
          ["Trade mode", title(first.trade.mode)],
          ...(blocked && first.accountLastFour ? [["Schwab account", `Ending in ${first.accountLastFour}`] satisfies Fact] : []),
          ...placement(desk, first, true),
          ["Symbol", symbolName(first.ticket.symbol)],
          [
            `Net ${mostly(preview.netDebitCents)}`,
            known(preview.netDebitCents, (cents) => money(Math.abs(cents))),
          ],
          ["Max loss", known(preview.maxLoss, bound)],
          ["Max profit", known(preview.maxProfit, bound)],
        ]}
      />
      {preview.estimated && <span className="text-xs text-muted">Modeled risk</span>}
      {orders.map((order, index) => (
        <section
          key={order.previewId}
          aria-label={`Order ${index + 1}`}
          className="flex flex-col gap-2 border-t border-line pt-2"
        >
          <h3 className="flex items-center justify-between font-semibold">
            Order {index + 1}
            {order.trade.role && <Badge>{title(order.trade.role)}</Badge>}
          </h3>
          <Warnings name="Order warnings" warnings={order.warnings} />
          <Legs desk={desk} preview={order} />
          <Facts facts={orderFacts(order)} />
        </section>
      ))}
    </div>
  );
}

export function orderStatus(order: OrderSummary): string {
  return order.rawStatus ?? title(order.status ?? order.submissionState);
}

function CancelButton({ desk, order }: { desk: Desk; order: OrderSummary }) {
  if (!isOpen(order)) return null;
  return (
    <Button
      disabled={!desk.canCancel(order)}
      onClick={() => desk.ask({ kind: "cancel", orderId: order.orderId, order })}
    >
      {order.status === "pendingCancel" ? "Cancel requested" : "Cancel order"}
    </Button>
  );
}

export function Result({ desk, order, positionId }: {
  desk: Desk;
  order: OrderSummary;
  positionId: string | null;
}) {
  const uncertain = isUncertain(order);
  return (
    <div className={BODY}>
      <strong className="font-semibold">{orderStatus(order)}</strong>
      <Badge tone={order.tradeMode === "live" ? "warn" : "info"}>{title(order.tradeMode)}</Badge>
      <p className="wrap-anywhere text-secondary">{order.orderId}</p>
      {order.statusMessage && <p role="alert">{order.statusMessage}</p>}
      {uncertain && (
        <Callout tone="warn">
          Status unresolved. Check your orders at Schwab before resubmitting.
        </Callout>
      )}
      <div className="flex flex-wrap gap-2">
        <CancelButton desk={desk} order={order} />
        <Button disabled={uncertain} onClick={() => desk.editAfterResult()}>
          New order
        </Button>
        {positionId && positionId !== desk.trade.positionId && !uncertain && (
          <ButtonLink href={builderHref(positionId)}>Open position</ButtonLink>
        )}
      </div>
    </div>
  );
}

const landed = (each: BatchOrder): boolean => each.kind === "sent" && !isRefused(each.order);

/** What became of each order, and where those that did not go are now. */
export function BatchResult({ desk, orders, positionId }: {
  desk: Desk;
  orders: BatchOrder[];
  positionId: string;
}) {
  const uncertain = desk.sentOrders.some(isUncertain);
  const sent = orders.filter(landed).length;
  const left = orders.length - sent;
  const here = positionId === desk.trade.positionId;
  return (
    <div className={BODY}>
      <strong role="status" className="font-semibold">
        {uncertain ? `${sent - desk.sentOrders.filter(isUncertain).length} of ${orders.length} orders confirmed`
          : left === 0 ? `${sent} orders sent`
          : `${sent} of ${orders.length} orders accepted`}
      </strong>
      {uncertain ? (
        <Callout tone="warn" role="alert">
          An order's status is unresolved. Check your orders at Schwab before resubmitting.
        </Callout>
      ) : left > 0 && (
        <Callout tone="warn" role="alert">
          {here
            ? "The others are in the draft, ready to change and review again."
            : "The others are waiting in the position's draft. Open it to change and review them again."}
        </Callout>
      )}
      <ul className="flex flex-col">
        {orders.map((each, index) => (
          <li
            key={each.kind === "sent" ? each.order.orderId : `unsent ${index}`}
            aria-label={`Order ${index + 1}`}
            className="flex flex-col gap-1.5 border-t border-line py-2"
          >
            <span className="flex items-center gap-2">
              <span className="font-semibold">Order {index + 1}</span>
              {each.kind === "sent"
                ? <Badge tone={orderTone(each.order)}>{orderStatus(each.order)}</Badge>
                : <Badge tone="warn">Not sent</Badge>}
            </span>
            {each.kind === "sent" ? (
              <>
                <span className="text-sm text-secondary">
                  {each.order.ticket.quantity} × {orderTerms(each.order)}
                </span>
                <span className="text-xs wrap-anywhere text-muted">{each.order.orderId}</span>
                {each.order.statusMessage && <p role="alert">{each.order.statusMessage}</p>}
                {isOpen(each.order) && <span><CancelButton desk={desk} order={each.order} /></span>}
              </>
            ) : (
              <span className="text-sm text-secondary">{each.reason}</span>
            )}
          </li>
        ))}
      </ul>
      <div className="flex flex-wrap gap-2">
        {!here && !uncertain && (
          <ButtonLink variant="primary" href={builderHref(positionId)}>Open position</ButtonLink>
        )}
        <Button disabled={uncertain} onClick={() => desk.editAfterResult()}>
          {here && left > 0 ? "Edit the rest" : "New order"}
        </Button>
      </div>
    </div>
  );
}
