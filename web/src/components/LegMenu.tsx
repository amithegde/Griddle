import { isBuy, type Desk } from "../desk";
import { grouped, known, legTitle, price } from "../format";
import { Icon } from "./Icons";
import { Menu, type Anchor } from "./Menu";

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
  const stats: [string, string, string?][] = [
    ["Bid", known(bid, price), "pos"],
    ["Ask", known(ask, price), "neg"],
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
      <div className="menu-title">{name}</div>
      <div className="menu-split">
        <div>
          <span className="menu-caption">Quantity</span>
          <span className="stepper">
            <button
              role="menuitem"
              className="step"
              aria-label="Fewer contracts"
              disabled={leg.order.quantity <= 1}
              onClick={() => desk.setLegQuantity(index, leg.order.quantity - 1)}
            >
              <Icon name="minus" size={12} />
            </button>
            <output aria-label="Quantity">{`${buy ? "" : "−"}${leg.order.quantity}`}</output>
            <button
              role="menuitem"
              className="step"
              aria-label="More contracts"
              onClick={() => desk.setLegQuantity(index, leg.order.quantity + 1)}
            >
              <Icon name="plus" size={12} />
            </button>
          </span>
        </div>
        <div>
          <span className="menu-caption">Price</span>
          <span className="menu-price">{known(quote?.mark, price)}</span>
        </div>
      </div>
      <dl className="menu-grid">
        {stats.map(([label, value, tone]) => (
          <div key={label}>
            <dt>{label}</dt>
            <dd className={tone}>{value}</dd>
          </div>
        ))}
      </dl>
      <button
        role="menuitem"
        className="menu-item"
        disabled={!desk.otherRight(index)}
        onClick={choose(() => desk.switchRight(index))}
      >
        <Icon name="swap" />
        <span>
          Switch to{" "}
          <span className={other === "call" ? "pos" : "neg"}>
            {other === "call" ? "Call" : "Put"}
          </span>
        </span>
      </button>
      <button role="menuitem" className="menu-item" onClick={choose(() => desk.flipSide(index))}>
        <Icon name="side" />
        <span>
          Switch to <span className={buy ? "neg" : "pos"}>{buy ? "Sell" : "Buy"}</span>
        </span>
      </button>
      <button
        role="menuitem"
        className="menu-item"
        onClick={choose(() => desk.startExpiryPick(index))}
      >
        <Icon name="calendar" />
        Change expiration
      </button>
      <button
        role="menuitem"
        className="menu-item"
        onClick={choose(() => desk.toggleExcluded(index))}
      >
        <Icon name={leg.excluded ? "eye" : "eyeOff"} />
        {leg.excluded ? "Include" : "Exclude"}
      </button>
      <button role="menuitem" className="menu-item" onClick={choose(() => desk.removeLeg(index))}>
        <Icon name="close" />
        Remove
      </button>
    </Menu>
  );
}
