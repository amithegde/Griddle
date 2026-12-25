import type { Desk, StrikeRow } from "../desk";
import { dayName, known, price, strike } from "../format";
import { Menu, MenuItem, MenuTitle, type Anchor } from "../ui/Menu";
import { cx } from "../ui/tone";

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
      <MenuTitle>{title}</MenuTitle>
      {CHOICES.map(([instruction, right]) => {
        const entry = row[right];
        const buy = instruction === "buyToOpen";
        return (
          <MenuItem
            key={`${instruction} ${right}`}
            end={`${known(entry?.quote?.bid, price)} / ${known(entry?.quote?.ask, price)}`}
            disabled={!entry || !desk.health}
            onClick={() => {
              onClose();
              if (entry) desk.addLeg(entry.contract, instruction);
            }}
          >
            {buy ? "Buy" : "Sell"}{" "}
            <span
              className={cx(
                "ml-1 inline-block rounded-full px-2 text-xs leading-5 font-semibold text-on-chip",
                right === "call" ? "bg-call" : "bg-put",
              )}
            >
              {right === "call" ? "Call" : "Put"}
            </span>
          </MenuItem>
        );
      })}
    </Menu>
  );
}
