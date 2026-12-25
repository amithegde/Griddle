import type { Desk, StrikeRow } from "../desk";
import { dayName, known, price, strike } from "../format";
import { Menu, type Anchor } from "./Menu";

const CHOICES = [
  ["buyToOpen", "call"],
  ["sellToOpen", "call"],
  ["buyToOpen", "put"],
  ["sellToOpen", "put"],
] as const;

export function AddMenu({
  desk,
  row,
  anchor,
  onClose,
}: {
  desk: Desk;
  row: StrikeRow;
  anchor: Anchor;
  onClose: (press?: Event) => void;
}) {
  const expiry = desk.activeExpiry;
  const title = `${strike(row.strike)}${expiry ? ` · ${dayName(expiry.date)}` : ""}`;
  return (
    <Menu anchor={anchor} label={`Add at ${title}`} onClose={onClose}>
      <div className="menu-title">{title}</div>
      {CHOICES.map(([instruction, right]) => {
        const entry = row[right];
        const buy = instruction === "buyToOpen";
        return (
          <button
            key={`${instruction} ${right}`}
            role="menuitem"
            className="menu-item"
            disabled={!entry || !desk.health}
            onClick={() => {
              onClose();
              if (entry) desk.addLeg(entry.contract, instruction);
            }}
          >
            <span>
              {buy ? "Buy" : "Sell"}{" "}
              <span className={right === "call" ? "pos" : "neg"}>
                {right === "call" ? "Call" : "Put"}
              </span>
            </span>
            <span className="menu-quote">
              {known(entry?.quote?.bid, price)} / {known(entry?.quote?.ask, price)}
            </span>
          </button>
        );
      })}
    </Menu>
  );
}
