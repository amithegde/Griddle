import type { OrderPreviewResponse, OrderSummary, PriceEffect } from "../api.gen";
import { isBuy, isOpen, isUncertain, type Desk, type Leg, type LimitUnit } from "../desk";
import {
  bound,
  contractName,
  effectName,
  easternTime,
  grouped,
  instructionName,
  known,
  legTitle,
  limitPrice,
  money,
  price,
  shortDate,
  symbolName,
  tifName,
  title,
  UNKNOWN,
} from "../format";
import { expiryColor } from "../expiry";
import { Badge } from "../ui/Badge";
import { Button, ButtonLink, IconButton } from "../ui/Button";
import { Callout } from "../ui/Callout";
import { Card, CardHeader } from "../ui/Card";
import { Field, Input, Select } from "../ui/Field";
import { Facts, type Fact } from "../ui/Figures";
import { Segmented } from "../ui/Segmented";
import { cx } from "../ui/tone";
import { modeTone } from "../orders";
import { builderHref } from "../pages";
import { PositionLegs } from "./PositionLegs";
import { OrderMode, PositionRole, TradeFields } from "./TradeFields";

/** The legs and their order, beside the builder and in view while it scrolls. */
export function SidePanel({ desk, className }: { desk: Desk; className?: string }) {
  const review = desk.ticket.kind === "review" ? desk.ticket.preview : null;
  return (
    <aside
      aria-label="Position and order"
      className={cx("flex min-h-0 flex-col gap-gutter", className)}
    >
      {desk.trade.positionId && (
        <Card label="Position orders" className="flex max-h-[34%] shrink-0 flex-col overflow-hidden">
          <CardHeader title="Position orders" note={desk.position?.orders.length} />
          {desk.positionError && (
            <p className="px-3 pb-2 text-sm text-warn">{desk.positionError} What is shown may be old.</p>
          )}
          <div className="min-h-0 overflow-y-auto [scrollbar-width:thin]">
            <PositionLegs desk={desk} />
          </div>
        </Card>
      )}
      <Card label="Legs" className="flex max-h-[45%] shrink-0 flex-col overflow-hidden">
        <CardHeader title={desk.trade.positionId ? "New order" : "Legs"} note={desk.legs.length}>
          <Button
            variant="soft"
            disabled={desk.builderLocked || desk.legs.length === 0}
            onClick={() => desk.clearLegs()}
          >
            Clear
          </Button>
        </CardHeader>
        {desk.legs.length === 0 ? (
          <p className="px-3 pb-3 text-muted">
            {desk.trade.positionId
              ? "Legs you add, close or roll make the position's next order."
              : "Add a leg from the strikes or the chain."}
          </p>
        ) : (
          <ul className="min-h-0 overflow-y-auto [scrollbar-width:thin]">
            {desk.legs.map((leg, index) => (
              <LegRow key={leg.id} desk={desk} leg={leg} index={index} />
            ))}
          </ul>
        )}
      </Card>
      <Card label="Order" className="flex min-h-0 flex-1 flex-col">
        <CardHeader title={review ? "Review order" : "Order"}>
          {(review || desk.trade.positionId) && (
            <Badge tone={modeTone(desk.trade.mode)}>{title(desk.trade.mode)}</Badge>
          )}
        </CardHeader>
        <div className="flex min-h-0 flex-1 flex-col gap-2 px-3 pb-3">
          <Ticket desk={desk} />
        </div>
      </Card>
    </aside>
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
          onClick={() => desk.ask({ kind: "legQuantity", index })}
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

/** The ticket's scrolling part. */
const BODY = "flex min-h-0 flex-1 flex-col gap-2.5 overflow-y-auto";

function Ticket({ desk }: { desk: Desk }) {
  const ticket = desk.ticket;
  switch (ticket.kind) {
    case "editing":
      return <Edit desk={desk} />;
    case "previewing":
      return <p role="status">Preparing review…</p>;
    case "sending":
      return <p role="status">Submitting order…</p>;
    case "review":
      return <Review desk={desk} preview={ticket.preview} />;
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

function Edit({ desk }: { desk: Desk }) {
  const reason = desk.reviewReason;
  const limit = desk.orderLimit;
  const atMarket = desk.orderExecution === "market";
  const cost = atMarket
    ? desk.analysis?.naturalDebitCents
    : desk.limitEdited && !limit ? null : desk.analysis?.netDebitCents;
  return (
    <>
      <div className={BODY}>
        {!desk.trade.positionId && <OrderMode desk={desk} />}
        <Field label="Quantity" inline>
          <Input
            className="max-w-24 text-right"
            inputMode="numeric"
            value={desk.quantityText}
            onChange={(event) => desk.setQuantity(event.target.value)}
          />
        </Field>
        <div className="flex items-center justify-between gap-2">
          <span className="text-sm text-secondary">Order type</span>
          <Segmented
            label="Order type"
            value={desk.orderExecution}
            options={[{ value: "limit", name: "Limit" }, { value: "market", name: "Market" }]}
            onChange={(execution) => desk.setOrderExecution(execution)}
          />
        </div>
        {atMarket ? (
          <p className="text-xs text-muted">Market orders use Day. The fill can differ from the quote.</p>
        ) : (
          <LimitFields desk={desk} />
        )}
        <div className="flex items-center justify-between gap-2">
          <span className="text-sm text-secondary">Time in force</span>
          <Segmented
            label="Time in force"
            value={desk.timeInForce}
            options={[{ value: "day", name: tifName.day }, { value: "gtc", name: tifName.gtc, disabled: atMarket ? "Market orders use Day" : undefined }]}
            onChange={(value) => desk.setTimeInForce(value)}
          />
        </div>
        {desk.trade.positionId ? (
          <PositionRole desk={desk} />
        ) : (
          <TradeFields key={desk.trade.mode} desk={desk} />
        )}
        {desk.ticketNote && (
          <Callout tone="warn" role="status">
            {desk.ticketNote}
          </Callout>
        )}
      </div>
      <div className="flex justify-between gap-2 border-t border-line pt-2 text-sm">
        <span className="text-secondary">
          {atMarket ? "Estimated " : "Net "}
          {cost != null && cost < 0 ? "credit" : "debit"}
        </span>
        <strong>{known(cost, (cents) => money(Math.abs(cents)))}</strong>
      </div>
      <Button
        variant="primary"
        size="lg"
        disabled={reason !== null}
        onClick={() => desk.review()}
      >
        Review order
      </Button>
      {reason && <p className="text-center text-xs text-muted">{reason}</p>}
    </>
  );
}

function LimitFields({ desk }: { desk: Desk }) {
  const market = desk.packageMarket;
  const limit = desk.orderLimit;
  const presets = market
    ? ([
        ["Bid", market.bid],
        ["Mid", market.mid],
        ["Ask", market.ask],
      ] as const)
    : [];
  const distance = desk.limitEdited ? (desk.analysis?.limitVsMid ?? null) : 0;
  const inDollars = desk.limitUnit === "cash";
  const direction = desk.priceEffect;
  return (
    <>
      <div className="flex items-center justify-between gap-2">
        <label htmlFor="limit" className="text-sm text-secondary">
          Limit per spread
        </label>
        <span className="grid shrink-0 grid-cols-[7.5rem_5.5rem] items-center gap-1.5">
          <Select
            aria-label="Price direction"
            className="w-full"
            value={desk.manualEffect ?? "auto"}
            onChange={(event) => {
              const value = event.target.value;
              desk.setPriceEffect(value === "auto" ? null : value as PriceEffect);
            }}
          >
            <option value="auto">
              {desk.manualEffect === null && direction ? `Auto: ${effectName[direction].toLowerCase()}` : "Auto"}
            </option>
            {desk.limitPricing?.effects.map((effect) => (
              <option key={effect} value={effect}>{effectName[effect]}</option>
            ))}
          </Select>
          <Input
            id="limit"
            className="max-w-24 text-right"
            inputMode="decimal"
            placeholder="0.00"
            disabled={desk.limitPricing === null}
            value={desk.limitText}
            onChange={(event) => desk.setLimit(event.target.value)}
          />
        </span>
      </div>
      <div className="flex flex-wrap items-center justify-end gap-2">
        {limit && inDollars && <span className="text-xs text-muted">{limitPrice(limit.price)} points</span>}
        <Segmented<LimitUnit>
          label="Limit units"
          value={desk.limitUnit}
          options={[
            { value: "cash", name: "Dollars", disabled: desk.limitPricing?.cashMultiplier ? undefined : "A shared contract multiplier is required" },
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
                <span>{inDollars ? "$" : ""}{desk.formatLimit(preset.price)}</span>
              </Button>
            ))}
          </div>
          {limit && distance !== null && (
            <p className="text-right text-xs text-muted">
              {distance === 0
                ? "At mid"
                : `${inDollars ? "$" : ""}${desk.formatLimit(distance)} ${distance > 0 ? "more expensive" : "less expensive"} than mid`}
              {market.stale && ", from old quotes"}
            </p>
          )}
        </>
      )}
    </>
  );
}

/** A review only shows contracts that are in the builder. */
function legName(desk: Desk, symbol: string): string {
  const leg = desk.legs.find((each) => each.order.symbol === symbol);
  return leg ? legTitle(leg.contract) : symbol;
}

function Review({ desk, preview }: { desk: Desk; preview: OrderPreviewResponse }) {
  const ticket = preview.ticket;
  const atMarket = ticket.execution === "market";
  const reference = atMarket ? preview.marketEstimate : ticket.limit;
  return (
    <div className={BODY}>
      <Callout tone={preview.trade.mode === "live" ? "warn" : "info"}>
        {preview.trade.mode === "live"
          ? preview.accountLastFour
            ? `Submitting this order sends it to the Schwab account ending in ${preview.accountLastFour}.`
            : "Submitting this order sends it to Schwab."
          : atMarket
            ? "Submitting books a simulated fill at the reviewed market estimate."
            : "Submitting books a simulated fill at the reviewed limit."}
      </Callout>
      {preview.warnings.length > 0 && (
        <Callout tone="warn" role="alert">
          <strong className="font-semibold">Order warnings</strong>
          {preview.warnings.map((warning) => (
            <p key={warning}>{warning}</p>
          ))}
        </Callout>
      )}
      {/* Submit sits away from where Review was, so a double click cannot send. */}
      <div className="flex gap-2">
        <Button size="lg" onClick={() => desk.invalidateReview("Review closed.")}>
          Back
        </Button>
        <Button
          variant="primary"
          size="lg"
          className="flex-1"
          disabled={!desk.quotesSuffice}
          onClick={() => desk.submit()}
        >
          {preview.trade.mode === "live" ? "Submit live order" : "Submit order"}
        </Button>
      </div>
      <div className="flex flex-col gap-1 rounded-md bg-raised px-2.5 py-2">
        {ticket.legs.map((leg) => {
          const [short, full] = instructionName[leg.instruction];
          return (
            <p
              key={`${leg.symbol} ${leg.instruction}`}
              title={leg.symbol}
              className="flex items-center gap-2"
            >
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
      <Facts
        facts={[
          ["Trade mode", title(preview.trade.mode)],
          ["Order role", preview.trade.role ? title(preview.trade.role) : "Assign later"],
          ["Position", desk.position?.name ?? preview.trade.positionId ?? (preview.trade.mode === "paper" ? "Create on submit" : "Assign from Orders")],
          ...(preview.trade.positionId
            ? []
            : [["Strategy", preview.trade.strategyId ?? "Unassigned"] satisfies Fact]),
          ["Schwab spread", preview.schwabStrategyType ?? UNKNOWN],
          ["Symbol", symbolName(ticket.symbol)],
          ["Strategy units", String(ticket.quantity)],
          ["Order type", atMarket ? "Market" : "Limit"],
          [
            atMarket ? "Estimated price per spread" : "Limit per spread",
            reference ? `${limitPrice(reference.price)} points ${effectName[reference.effect]}` : UNKNOWN,
          ],
          ["Time in force", tifName[ticket.timeInForce]],
          [
            `${atMarket ? "Estimated net" : "Net"} ${(preview.netDebitCents ?? 0) < 0 ? "credit" : "debit"}`,
            known(preview.netDebitCents, (cents) => money(Math.abs(cents))),
          ],
          ["Fees", known(preview.feesCents, money)],
          ["Buying power", known(preview.buyingPowerChangeCents, money)],
          ["Max loss", known(preview.maxLoss, bound)],
          ["Max profit", known(preview.maxProfit, bound)],
        ]}
      />
      {preview.estimated && <span className="text-xs text-muted">Modeled risk</span>}
    </div>
  );
}

export function orderStatus(order: OrderSummary): string {
  return order.rawStatus ?? title(order.status ?? order.submissionState);
}

function Result({ desk, order, positionId }: {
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
        {isOpen(order) && (
          <Button
            disabled={!desk.canCancel(order)}
            onClick={() => desk.ask({ kind: "cancel", orderId: order.orderId })}
          >
            {order.status === "pendingCancel" ? "Cancel requested" : "Cancel order"}
          </Button>
        )}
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
