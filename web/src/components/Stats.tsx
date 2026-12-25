import { useRef, useState } from "react";

import type { AnalyzeResponse, Breakeven, CurvePoint } from "../api.gen";
import type { Desk } from "../desk";
import { bound, grouped, groupedPrice, known, money, UNKNOWN } from "../format";
import { Icon } from "./Icons";
import { useSize } from "./useSize";

/** Wide enough to show both pages at once. */
const BOTH_PX = 1500;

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

export interface Field {
  name: string;
  value: string;
  tone?: string;
  mark?: "up" | "down";
  symbol?: string;
}

const GREEKS = [
  ["DELTA", "delta", "Δ", 2],
  ["THETA", "theta", "Θ", 2],
  ["GAMMA", "gamma", "Γ", 4],
  ["VEGA", "vega", "ν", 2],
  ["RHO", "rho", "ρ", 2],
] as const;

export function figures(analysis: AnalyzeResponse | undefined): [Field[], Field[]] {
  const debit = analysis?.netDebitCents ?? null;
  const prefix = analysis?.estimated ? "≈ " : "";
  const estimate = (text: string) => (text === UNKNOWN ? text : `${prefix}${text}`);
  const curve = analysis?.curves.find((each) => each.kind === "frontExpiry")?.points;
  const summary: Field[] = [
    {
      name: debit !== null && debit < 0 ? "NET CREDIT" : "NET DEBIT",
      value: estimate(known(debit, (cents) => money(Math.abs(cents)))),
    },
    { name: "MAX LOSS", value: estimate(known(analysis?.maxLoss, bound)), tone: "neg", mark: "down" },
    { name: "MAX PROFIT", value: estimate(known(analysis?.maxProfit, bound)), tone: "pos", mark: "up" },
    {
      name: "CHANCE OF PROFIT",
      value: known(analysis?.chanceOfProfit, (chance) => `${Math.round(chance * 100)}%`),
    },
    {
      name: "BREAKEVENS",
      value: estimate(known(analysis?.breakevens, (points) => breakevenText(points, curve))),
    },
  ];
  const greeks: Field[] = GREEKS.map(([name, key, symbol, decimals]) => ({
    name,
    symbol,
    tone: `greek-${key}`,
    value: known(analysis?.greeks?.[key], (value) => grouped(value, decimals)),
  }));
  return [summary, greeks];
}

export function Figures({ fields, estimated }: { fields: Field[]; estimated: boolean }) {
  return fields.map((field) => (
    <div key={field.name} className={field.name === "BREAKEVENS" ? "wide" : ""}>
      <dt className="label">
        {field.name}
        {field.symbol && <span className={field.tone}> {field.symbol}</span>}
      </dt>
      <dd
        className={field.symbol ? "" : (field.tone ?? "")}
        title={estimated ? "Modeled at the front expiry" : undefined}
      >
        {field.mark && <Icon name={field.mark} size={12} />}
        {field.value}
      </dd>
    </div>
  ));
}

export function Stats({ desk }: { desk: Desk }) {
  const box = useRef<HTMLDivElement>(null);
  const { width } = useSize(box, 800, 50);
  const [page, setPage] = useState(0);
  const shown = desk.shown;
  const pages = figures(shown?.analysis);
  const both = width >= BOTH_PX;
  const visible = both ? pages.flat() : pages[page]!;
  return (
    <div
      ref={box}
      className={`stats panel ${desk.health ? "" : "offline"} ${shown?.pending ? "pending" : ""}`}
    >
      {!both && (
        <button
          className="pager"
          aria-label="Previous figures"
          disabled={page === 0}
          onClick={() => setPage(0)}
        >
          <Icon name="left" />
        </button>
      )}
      <dl>
        <Figures fields={visible} estimated={shown?.analysis.estimated ?? false} />
      </dl>
      {!both && (
        <button
          className="pager"
          aria-label="More figures"
          disabled={page === 1}
          onClick={() => setPage(1)}
        >
          <Icon name="right" />
        </button>
      )}
    </div>
  );
}
