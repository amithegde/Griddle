import type { Breakeven } from "../api.gen";
import type { Desk } from "../desk";
import { bound, known, money, price, UNKNOWN } from "../format";

function breakevens(points: Breakeven[]): string {
  if (points.length === 0) return "None";
  return points
    .map((point) =>
      point.kind === "point"
        ? price(point.spot)
        : `${price(point.low)} to ${known(point.high, price)}`,
    )
    .join(" · ");
}

export function Stats({ desk }: { desk: Desk }) {
  const analysis = desk.analysis;
  const debit = analysis?.netDebitCents ?? null;
  const prefix = analysis?.estimated ? "≈ " : "";
  const fields: [string, string, string][] = [
    [
      debit !== null && debit < 0 ? "NET CREDIT" : "NET DEBIT",
      known(debit, (cents) => money(Math.abs(cents))),
      "",
    ],
    ["MAX LOSS", known(analysis?.maxLoss, bound), "neg"],
    ["MAX PROFIT", known(analysis?.maxProfit, bound), "pos"],
    ["BREAKEVENS", known(analysis?.breakevens, breakevens), "info"],
  ];
  return (
    <dl className={`stats ${desk.health ? "" : "offline"}`}>
      {fields.map(([name, amount, tone]) => (
        <div key={name}>
          <dt className="label">{name}</dt>
          <dd className={tone} title={analysis?.estimated ? "Modeled at the front expiry" : ""}>
            {amount === UNKNOWN ? amount : `${prefix}${amount}`}
          </dd>
        </div>
      ))}
    </dl>
  );
}
