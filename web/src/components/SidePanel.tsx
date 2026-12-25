import type { OrderPreviewResponse, OrderSummary } from "../api.gen";
import { isBuy, isOpen, isUncertain, type Desk, type Leg } from "../desk";
import {
  bound,
  contractName,
  effectName,
  expiry,
  instructionName,
  known,
  legTitle,
  limitPrice,
  money,
  price,
  symbolName,
  tifName,
  title,
  UNKNOWN,
} from "../format";
import { Icon } from "./Icons";
import { ModeBadge } from "./ModeBadge";

export function SidePanel({ desk }: { desk: Desk }) {
  return (
    <aside className="side">
      <div className="legs-card panel">
      <div className="side-head">
        <span className="label">LEGS ({desk.legs.length})</span>
        <button
          className="button"
          disabled={desk.builderLocked || desk.legs.length === 0}
          onClick={() => desk.clearLegs()}
        >
          Clear
        </button>
      </div>
      <ul className="legs">
        {desk.legs.length === 0 && <li className="muted">Add a leg from the strikes or the chain.</li>}
        {desk.legs.map((leg, index) => (
          <LegRow key={leg.id} desk={desk} leg={leg} index={index} />
        ))}
      </ul>
      </div>
      <div className="ticket panel">
        <div className="side-title">
          <span className="label">ORDER</span>
          <ModeBadge live={desk.health?.liveOrders ?? null} />
        </div>
        <Ticket desk={desk} />
      </div>
    </aside>
  );
}

function LegRow({ desk, leg, index }: { desk: Desk; leg: Leg; index: number }) {
  const locked = desk.builderLocked;
  const buy = isBuy(leg.order.instruction);
  const color = desk.expiryIndex(leg.contract.expiration.key);
  const selected = desk.selectedLeg === index;
  return (
    <li
      className={`leg ${selected ? "selected" : ""} ${leg.excluded ? "excluded" : ""}`}
      aria-current={selected}
      onClick={() => desk.selectLeg(selected ? null : index)}
    >
      <span onClick={(event) => event.stopPropagation()}>
        <button
          className={`button ${buy ? "pos" : "neg"}`}
          aria-label={`Change side of leg ${index + 1}`}
          disabled={locked}
          onClick={() => desk.flipSide(index)}
        >
          {buy ? "+" : "−"}
        </button>
        <button
          className="button"
          aria-label={`Quantity of leg ${index + 1}`}
          disabled={locked}
          onClick={() => desk.ask({ kind: "legQuantity", index })}
        >
          {leg.order.quantity}
        </button>
      </span>
      <span className={color === null ? "muted" : `expiry-text-${(color % 4) + 1}`}>
        {expiry(leg.contract.expiration.key)}
      </span>
      <span className="leg-name">{contractName(leg.contract)}</span>
      <span>{known(desk.quote(leg.order.symbol)?.mark, price)}</span>
      <button
        className="icon-button"
        aria-label={`${leg.excluded ? "Include" : "Exclude"} leg ${index + 1}`}
        title={leg.excluded ? "Include" : "Exclude"}
        aria-pressed={leg.excluded === true}
        disabled={locked}
        onClick={(event) => {
          event.stopPropagation();
          desk.toggleExcluded(index);
        }}
      >
        <Icon name={leg.excluded ? "eyeOff" : "eye"} />
      </button>
      <button
        className="icon-button"
        aria-label={`Remove leg ${index + 1}`}
        disabled={locked}
        onClick={(event) => {
          event.stopPropagation();
          desk.removeLeg(index);
        }}
      >
        <Icon name="close" />
      </button>
    </li>
  );
}

function Ticket({ desk }: { desk: Desk }) {
  const ticket = desk.ticket;
  switch (ticket.kind) {
    case "editing":
      return <Edit desk={desk} />;
    case "previewing":
      return <p className="busy">Preparing review…</p>;
    case "sending":
      return <p className="busy">Submitting order…</p>;
    case "review":
      return <Review desk={desk} preview={ticket.preview} />;
    case "result":
      return <Result desk={desk} order={ticket.order} />;
    case "unknown":
      return (
        <div className="ticket-body">
          <p className="warn" role="alert">
            Status unknown. Check your orders at Schwab before resubmitting.
          </p>
          <div className="actions">
            <button
              className="button"
              disabled={!desk.health}
              onClick={() => desk.ask({ kind: "reconciled" })}
            >
              Reconciled…
            </button>
          </div>
        </div>
      );
  }
}

function Edit({ desk }: { desk: Desk }) {
  const reason = desk.reviewReason;
  const market = desk.packageMarket;
  const limit = desk.orderLimit;
  const presets = market
    ? ([
        ["Bid", market.bid],
        ["Mid", market.mid],
        ["Ask", market.ask],
      ] as const)
    : [];
  const distance = desk.manualEffect === null ? 0 : (desk.analysis?.limitVsMid ?? null);
  return (
    <>
      <div className="ticket-body">
        <label className="field">
          Quantity
          <input
            className="input"
            inputMode="numeric"
            autoComplete="off"
            value={desk.quantityText}
            onChange={(event) => desk.setQuantity(event.target.value)}
          />
        </label>
        <div className="field">
          <label htmlFor="limit">Limit</label>
          <input
            id="limit"
            className="input"
            inputMode="decimal"
            autoComplete="off"
            placeholder="0.00"
            value={desk.limitText}
            onChange={(event) => desk.setLimit(event.target.value)}
          />
          <button className="button" aria-label="Price effect" onClick={() => desk.cycleEffect()}>
            {desk.priceEffect ? effectName[desk.priceEffect] : "Auto"}
          </button>
        </div>
        {market && (
          <>
            <div className="presets">
              {presets.map(([name, preset]) => (
                <button key={name} className="button" onClick={() => desk.applyPreset(preset)}>
                  {name} {limitPrice(preset.price)}
                </button>
              ))}
            </div>
            {limit && distance !== null && (
              <p className="secondary small">
                {distance === 0
                  ? "At mid"
                  : `${limitPrice(distance)} ${distance > 0 ? "more" : "less"} than mid`}
              </p>
            )}
          </>
        )}
        <div className="field">
          Time in force
          <button className="button" onClick={() => desk.toggleTimeInForce()}>
            {tifName[desk.timeInForce]}
          </button>
        </div>
        <hr />
        <Detail name="Cost" value={known(desk.analysis?.netDebitCents, money)} />
        <Detail name="Fees" value={UNKNOWN} />
        <Detail name="Buying power" value={UNKNOWN} />
        {desk.ticketNote && (
          <p className="warn" role="status">
            {desk.ticketNote}
          </p>
        )}
      </div>
      <button className="button primary" disabled={reason !== null} onClick={() => desk.review()}>
        Review order
      </button>
      {reason && <p className="muted small">{reason}</p>}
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
  return (
    <div className="ticket-body">
      <div className="side-title">
        <span className="label">REVIEW ORDER</span>
        <ModeBadge live={preview.liveOrders} />
      </div>
      {preview.warnings.length > 0 && (
        <div className="warnings" role="alert">
          <strong>Order warnings</strong>
          {preview.warnings.map((warning) => (
            <p key={warning}>{warning}</p>
          ))}
        </div>
      )}
      {/* Submit sits away from where Review was, so a double click cannot send. */}
      <div className="actions">
        <button className="button" onClick={() => desk.invalidateReview("Review closed.")}>
          Back
        </button>
        <button
          className="button primary"
          disabled={!desk.tradingFeed}
          onClick={() => desk.submit()}
        >
          Submit order
        </button>
      </div>
      {ticket.legs.map((leg) => (
        <p key={`${leg.symbol} ${leg.instruction}`} title={leg.symbol}>
          {instructionName[leg.instruction]} {leg.quantity} · {legName(desk, leg.symbol)}
        </p>
      ))}
      <Detail name="Symbol" value={symbolName(ticket.symbol)} />
      <Detail name="Strategy units" value={String(ticket.quantity)} />
      <Detail
        name="Limit per unit"
        value={`${limitPrice(ticket.limit.price)} ${effectName[ticket.limit.effect]}`}
      />
      <Detail name="Time in force" value={tifName[ticket.timeInForce]} />
      <Detail name="Net cost" value={known(preview.netDebitCents, money)} />
      <Detail name="Fees" value={known(preview.feesCents, money)} />
      <Detail name="Buying power" value={known(preview.buyingPowerChangeCents, money)} />
      <Detail name="Max loss" value={known(preview.maxLoss, bound)} />
      <Detail name="Max profit" value={known(preview.maxProfit, bound)} />
      {preview.estimated && <span className="label">MODELED RISK</span>}
    </div>
  );
}

export function orderStatus(order: OrderSummary): string {
  return order.rawStatus ?? title(order.status ?? order.submissionState);
}

function Result({ desk, order }: { desk: Desk; order: OrderSummary }) {
  const uncertain = isUncertain(order);
  return (
    <div className="ticket-body">
      <span className="label">{orderStatus(order)}</span>
      <p className="break">{order.orderId}</p>
      {order.statusMessage && <p role="alert">{order.statusMessage}</p>}
      {uncertain && (
        <p className="warn">Status unresolved. Check your orders at Schwab before resubmitting.</p>
      )}
      <div className="actions">
        {isOpen(order) && (
          <button
            className="button"
            disabled={!desk.canCancel(order)}
            onClick={() => desk.ask({ kind: "cancel", orderId: order.orderId })}
          >
            {order.status === "pendingCancel" ? "Cancel requested" : "Cancel order"}
          </button>
        )}
        <button className="button" disabled={uncertain} onClick={() => desk.editAfterResult()}>
          New order
        </button>
      </div>
    </div>
  );
}

function Detail({ name, value }: { name: string; value: string }) {
  return (
    <div className="detail">
      <span className="secondary">{name}</span>
      <span>{value}</span>
    </div>
  );
}
