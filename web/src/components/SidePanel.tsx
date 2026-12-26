import type { PriceEffect } from "../api.gen";
import type { Desk, LimitUnit } from "../desk";
import { effectName, known, limitPrice, money, tifName, title } from "../format";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";
import { Callout } from "../ui/Callout";
import { Card, CardHeader } from "../ui/Card";
import { Field, Input, Select } from "../ui/Field";
import { Segmented } from "../ui/Segmented";
import { cx } from "../ui/tone";
import { modeTone } from "../orders";
import { DraftLegs } from "./DraftLegs";
import { BatchResult, BatchReview, BODY, Result, Review } from "./OrderOutcome";
import { PositionLegs } from "./PositionLegs";
import { OrderMode, PositionRole, TradeFields } from "./TradeFields";

/** The legs and their orders, beside the builder and in view while it scrolls. */
export function SidePanel({ desk, className, profitTarget = false }: {
  desk: Desk;
  className?: string;
  profitTarget?: boolean;
}) {
  const { kind } = desk.ticket;
  const review = kind === "review" || kind === "batchReview";
  const several = desk.orders.length > 1;
  const heading = kind === "batchReview" ? "Review orders"
    : review ? "Review order"
    : several && kind === "editing" ? `Order ${desk.orderNumber(desk.order)} of ${desk.orders.length}`
    : "Order";
  return (
    <aside
      aria-label="Position and order"
      className={cx("flex min-h-0 flex-col gap-gutter", className)}
    >
      {desk.trade.positionId && !profitTarget && desk.order.orderExecution !== "stop" && (
        <Card label="Position orders" className="flex max-h-[26%] shrink-0 flex-col overflow-hidden">
          <CardHeader title="Position orders" note={desk.position?.orders.length} />
          {desk.positionError && (
            <p className="px-3 pb-2 text-sm text-warn">{desk.positionError} What is shown may be old.</p>
          )}
          <div className="min-h-0 overflow-y-auto [scrollbar-width:thin]">
            <PositionLegs desk={desk} />
          </div>
        </Card>
      )}
      <Card
        label="Legs"
        className={cx(
          "flex shrink-0 flex-col overflow-hidden",
          // The ticket keeps the larger part.
          desk.trade.positionId ? "max-h-[32%]" : "max-h-[45%]",
        )}
      >
        <CardHeader
          title={several ? "New orders" : desk.trade.positionId ? "New order" : "Legs"}
          note={several ? desk.orders.length : desk.legs.length}
        >
          {!profitTarget && <Button
            variant="soft"
            icon="plus"
            title="Start another order. All of them are charted, reviewed and sent together."
            disabled={desk.builderLocked || desk.legs.length === 0 || desk.ordersFull}
            onClick={() => desk.addOrder()}
          >
            Order
          </Button>}
          <Button
            variant="soft"
            disabled={desk.builderLocked || desk.allLegs.length === 0}
            onClick={() => desk.clearLegs()}
          >
            Clear
          </Button>
        </CardHeader>
        <DraftLegs desk={desk} />
      </Card>
      <Card label="Order" className="flex min-h-0 flex-1 flex-col">
        <CardHeader title={heading}>
          {(review || desk.trade.positionId) && (
            <Badge tone={modeTone(desk.trade.mode)}>{title(desk.trade.mode)}</Badge>
          )}
        </CardHeader>
        <div className="flex min-h-0 flex-1 flex-col gap-2 px-3 pb-3">
          <Ticket desk={desk} profitTarget={profitTarget} />
        </div>
      </Card>
    </aside>
  );
}

function Ticket({ desk, profitTarget }: { desk: Desk; profitTarget: boolean }) {
  const ticket = desk.ticket;
  switch (ticket.kind) {
    case "editing":
      return <Edit desk={desk} profitTarget={profitTarget} />;
    case "previewing":
      return <p role="status">Preparing review…</p>;
    case "sending":
      return <p role="status">Submitting order…</p>;
    case "review":
      return <Review desk={desk} preview={ticket.preview} />;
    case "batchReview":
      return <BatchReview desk={desk} preview={ticket.preview} />;
    case "batchResult":
      return <BatchResult desk={desk} orders={ticket.orders} positionId={ticket.positionId} />;
    case "result":
      return <Result desk={desk} order={ticket.order} positionId={ticket.positionId} />;
    case "unknown":
      return (
        <div className={BODY}>
          <Callout tone="warn" role="alert">
            Status unknown. Check your orders at Schwab before resubmitting.
          </Callout>
          <Button
            className="self-start"
            disabled={!desk.health}
            onClick={() => desk.ask({ kind: "reconciled" })}
          >
            Reconciled…
          </Button>
        </div>
      );
  }
}

function Edit({ desk, profitTarget }: { desk: Desk; profitTarget: boolean }) {
  const { order, cost, placed } = desk;
  const reason = desk.reviewReason;
  const atMarket = order.orderExecution === "market";
  const stop = order.orderExecution === "stop";
  const canStop = desk.stopAvailable(order);
  const several = placed.length > 1;
  const estimated = placed.some((each) => each.orderExecution === "market");
  return (
    <>
      <div className={BODY}>
        {!desk.trade.positionId && <OrderMode desk={desk} />}
        <Field label="Quantity" inline>
          <Input
            className="max-w-24 text-right"
            inputMode="numeric"
            value={order.quantityText}
            onChange={(event) => desk.setQuantity(event.target.value)}
          />
        </Field>
        {!profitTarget && <div className="flex items-center justify-between gap-2">
          <span className="text-sm text-secondary">Order type</span>
          <Segmented
            label="Order type"
            value={order.orderExecution}
            options={[
              { value: "limit", name: "Limit" }, { value: "market", name: "Market" },
              ...(canStop || stop ? [{ value: "stop" as const, name: "Stop" }] : []),
            ]}
            onChange={(execution) => desk.setOrderExecution(execution)}
          />
        </div>}
        {atMarket ? (
          <p className="text-xs text-muted">Market orders use Day. The fill can differ from the quote.</p>
        ) : stop ? (
          <Field label="Stop price (points)" inline>
            <Input className="max-w-24 text-right" inputMode="decimal" value={order.stopPriceText}
              onChange={(event) => desk.setStopPrice(event.target.value)} />
          </Field>
        ) : (
          <LimitFields desk={desk} profitTarget={profitTarget} />
        )}
        <div className="flex items-center justify-between gap-2">
          <span className="text-sm text-secondary">Time in force</span>
          <Segmented
            label="Time in force"
            value={order.timeInForce}
            options={[{ value: "day", name: tifName.day }, { value: "gtc", name: tifName.gtc, disabled: atMarket ? "Market orders use Day" : undefined }]}
            onChange={(value) => desk.setTimeInForce(value)}
          />
        </div>
        {desk.trade.positionId ? (
          // The host tells the role of each of several orders from its legs.
          !several && !profitTarget && !stop && <PositionRole desk={desk} />
        ) : (
          <TradeFields key={desk.trade.mode} desk={desk} />
        )}
        {desk.ticketNote && (
          <Callout tone="warn" role="status">
            {desk.ticketNote}
          </Callout>
        )}
      </div>
      {!stop && <div className="flex justify-between gap-2 border-t border-line pt-2 text-sm">
        <span className="text-secondary">
          {estimated ? "Estimated " : "Net "}
          {cost !== null && cost < 0 ? "credit" : "debit"}
          {several && ` of ${placed.length} orders`}
        </span>
        <strong>{known(cost, (cents) => money(Math.abs(cents)))}</strong>
      </div>}
      <Button
        variant="primary"
        size="lg"
        disabled={reason !== null}
        onClick={() => desk.review()}
      >
        {several ? `Review ${placed.length} orders` : "Review order"}
      </Button>
      {reason && <p className="text-center text-xs text-muted">{reason}</p>}
    </>
  );
}

function LimitFields({ desk, profitTarget }: { desk: Desk; profitTarget: boolean }) {
  const { order } = desk;
  const market = order.packageMarket;
  const limit = order.orderLimit;
  const presets = market
    ? ([
        ["Bid", market.bid],
        ["Mid", market.mid],
        ["Ask", market.ask],
      ] as const)
    : [];
  const distance = order.limitEdited ? (order.analysis?.limitVsMid ?? null) : 0;
  const inDollars = order.limitUnit === "cash";
  const direction = order.priceEffect;
  return (
    <>
      <div className="flex items-center justify-between gap-2">
        <label htmlFor="limit" className="text-sm text-secondary">
          {profitTarget ? "Target per spread" : "Limit per spread"}
        </label>
        <span className="grid shrink-0 grid-cols-[7.5rem_5.5rem] items-center gap-1.5">
          <Select
            aria-label="Price direction"
            className="w-full"
            value={order.manualEffect ?? "auto"}
            onChange={(event) => {
              const value = event.target.value;
              desk.setPriceEffect(value === "auto" ? null : value as PriceEffect);
            }}
          >
            <option value="auto">
              {order.manualEffect === null && direction ? `Auto: ${effectName[direction].toLowerCase()}` : "Auto"}
            </option>
            {order.limitPricing?.effects.map((effect) => (
              <option key={effect} value={effect}>{effectName[effect]}</option>
            ))}
          </Select>
          <Input
            id="limit"
            className="max-w-24 text-right"
            inputMode="decimal"
            placeholder="0.00"
            disabled={order.limitPricing === null}
            value={order.limitText}
            onChange={(event) => desk.setLimit(event.target.value)}
          />
        </span>
      </div>
      <div className="flex flex-wrap items-center justify-end gap-2">
        {limit && inDollars && <span className="text-xs text-muted">{limitPrice(limit.price)} points</span>}
        <Segmented<LimitUnit>
          label="Limit units"
          value={order.limitUnit}
          options={[
            { value: "cash", name: "Dollars", disabled: order.limitPricing?.cashMultiplier ? undefined : "A shared contract multiplier is required" },
            { value: "points", name: "Points" },
          ]}
          onChange={(unit) => desk.setLimitUnit(unit)}
        />
      </div>
      {market && (
        <>
          <div className="flex gap-1.5">
            {presets.map(([name, preset]) => (
              <Button
                key={name}
                variant="soft"
                className="h-auto! min-w-0 flex-1 flex-col gap-0! px-1.5! py-1"
                onClick={() => desk.applyPreset(preset)}
              >
                <span className="text-xs text-muted">{name} · {effectName[preset.effect]}</span>
                <span>{inDollars ? "$" : ""}{order.formatLimit(preset.price)}</span>
              </Button>
            ))}
          </div>
          {limit && distance !== null && (
            <p className="text-right text-xs text-muted">
              {distance === 0
                ? "At mid"
                : `${inDollars ? "$" : ""}${order.formatLimit(distance)} ${distance > 0 ? "more expensive" : "less expensive"} than mid`}
              {market.stale && ", from old quotes"}
            </p>
          )}
        </>
      )}
    </>
  );
}
