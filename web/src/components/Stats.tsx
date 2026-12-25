import type { AnalyzeResponse, Breakeven, CurvePoint } from "../api.gen";
import type { Desk } from "../desk";
import { bound, grouped, groupedPrice, known, money, UNKNOWN } from "../format";
import { Card } from "../ui/Card";
import { Figures, type Figure } from "../ui/Figures";
import { cx } from "../ui/tone";

/** Breakevens as text, saying on which side the shown curve gains, if it shows. */
export function breakevenText(points: Breakeven[], curve: CurvePoint[] | undefined): string {
  if (points.length === 0) return "None";
  const [low, high] = points;
  const gains = (from: number, to: number) =>
    curve?.some(({ spot, profitLossCents }) => spot > from && spot < to && (profitLossCents ?? 0) > 0);
  if (points.length === 1 && low?.kind === "point") {
    const above = gains(low.spot, Infinity);
    if (above !== gains(-Infinity, low.spot)) {
      return `${above ? "Above" : "Below"} ${groupedPrice(low.spot)}`;
    }
  }
  if (points.length === 2 && low?.kind === "point" && high?.kind === "point") {
    const range = `${groupedPrice(low.spot)} - ${groupedPrice(high.spot)}`;
    if (gains(low.spot, high.spot)) return `Between ${range}`;
    if (gains(-Infinity, low.spot) && gains(high.spot, Infinity)) return `Outside ${range}`;
  }
  return points
    .map((point) =>
      point.kind === "point"
        ? groupedPrice(point.spot)
        : `${groupedPrice(point.low)} to ${known(point.high, groupedPrice)}`,
    )
    .join(" · ");
}

const GREEKS = [
  ["Delta", "delta", 2],
  ["Theta", "theta", 2],
  ["Gamma", "gamma", 4],
  ["Vega", "vega", 2],
  ["Rho", "rho", 2],
] as const;

/** The position's cost, extremes and odds, as the host reports them. */
export function summary(analysis: AnalyzeResponse | undefined): Figure[] {
  const debit = analysis?.netDebitCents ?? null;
  const prefix = analysis?.estimated ? "≈ " : "";
  const estimate = (text: string) => (text === UNKNOWN ? text : `${prefix}${text}`);
  const curve = analysis?.curves.find((each) => each.kind === "frontExpiry")?.points;
  const figures: Figure[] = [
    {
      name: debit !== null && debit < 0 ? "Net credit" : "Net debit",
      value: estimate(known(debit, (cents) => money(Math.abs(cents)))),
    },
    {
      name: "Max loss",
      value: estimate(known(analysis?.maxLoss, bound)),
      tone: "neg",
      icon: "down",
    },
    {
      name: "Max profit",
      value: estimate(known(analysis?.maxProfit, bound)),
      tone: "pos",
      icon: "up",
    },
    {
      name: "Chance of profit",
      value: known(analysis?.chanceOfProfit, (chance) => `${Math.round(chance * 100)}%`),
    },
    {
      name: "Breakevens at expiry",
      value: estimate(known(analysis?.breakevens, (points) => breakevenText(points, curve))),
    },
  ];
  const title = analysis?.estimated ? "Modeled at the front expiry" : undefined;
  // An unknown extreme is neither a loss nor a profit.
  return figures.map((figure) =>
    figure.value === UNKNOWN ? { name: figure.name, value: UNKNOWN } : { ...figure, title },
  );
}

export function Stats({ desk }: { desk: Desk }) {
  const shown = desk.shown;
  const greeks = shown?.analysis.greeks;
  return (
    <Card
      label="Position figures"
      className={cx("flex shrink-0 flex-col gap-1.5 px-3 py-2", !desk.health && "opacity-65")}
    >
      <Figures figures={summary(shown?.analysis)} dim={shown?.pending} />
      <dl className="flex flex-wrap gap-x-6 gap-y-1 border-t border-line pt-1.5 text-sm">
        {GREEKS.map(([name, key, decimals]) => (
          <div key={key} className="flex flex-auto gap-1.5">
            <dt className="text-muted">{name}</dt>
            <dd className={cx("font-semibold", shown?.pending && "opacity-60")}>
              {known(greeks?.[key], (value) => grouped(value, decimals))}
            </dd>
          </div>
        ))}
      </dl>
    </Card>
  );
}
