import { Legend } from "../charts/Frame";
import { LineChart } from "../charts/LineChart";
import { MirrorBars } from "../charts/MirrorBars";
import { SERIES } from "../charts/series";
import { PRICE_SCALE } from "../api.gen";
import type { Desk, StrikeRow } from "../desk";
import { dayName, grouped, symbolName, UNKNOWN } from "../format";
import { Card, CardHeader, Empty } from "../ui/Card";
import { cx } from "../ui/tone";

/** Percent either side of spot, until the payoff has a range. */
const DEFAULT_RANGE = 5;

const KEYS = [
  { name: "Calls", mark: SERIES.call.bg },
  { name: "Puts", mark: SERIES.put.bg },
];

const percent = (value: number, decimals = 1) => `${grouped(value, decimals)}%`;
const strikePrice = (value: number, decimals = value % 1 === 0 ? 0 : 2) => grouped(value, decimals);
const count = (value: number) => grouped(value, 0);

/** The active expiry's volatility and open interest, over the payoff's price range. */
export function ChainCharts({ desk, className }: { desk: Desk; className?: string }) {
  const spot = desk.spot;
  const range =
    desk.scenario.range ?? desk.shown?.analysis.rangePercent ?? DEFAULT_RANGE;
  const domain: [number, number] | null =
    spot === null
      ? null
      : [(spot / PRICE_SCALE) * (1 - range / 100), (spot / PRICE_SCALE) * (1 + range / 100)];
  const rows = domain
    ? desk.chain
        .map((row) => ({ row, x: row.strike / PRICE_SCALE }))
        .filter(({ x }) => x >= domain[0] && x <= domain[1])
    : [];
  // Only the side out of the money: both sides' lines would hide each other.
  const iv = (right: "call" | "put") =>
    rows
      .filter(({ row }) => (right === "call" ? row.strike >= spot! : row.strike < spot!))
      .map(({ row, x }) => {
        const value = row[right]?.quote?.impliedVolatility ?? null;
        return { x, y: value === null ? null : value * 100 };
      });
  const open = (row: StrikeRow, right: "call" | "put") => row[right]?.quote?.openInterest ?? null;
  const calls = iv("call");
  const puts = iv("put");
  const bars = rows.map(({ row, x }) => ({ x, up: open(row, "call"), down: open(row, "put") }));
  const mark =
    spot === null ? undefined : { x: spot / PRICE_SCALE, label: symbolName(desk.symbol) };
  const date = desk.activeExpiry ? dayName(desk.activeExpiry.date) : UNKNOWN;
  const missing = !desk.health
    ? `${UNKNOWN} Offline`
    : desk.chain.length === 0
      ? (desk.marketError ??
        (desk.marketLoading ? "Loading option chain…" : "No listed contracts."))
      : `${UNKNOWN} Not reported for these strikes`;
  return (
    <div className={cx("@container min-w-0", !desk.health && "opacity-65", className)}>
      <div className="grid h-full auto-rows-[minmax(288px,1fr)] gap-gutter @2xl:grid-cols-2">
        <Card label="Implied volatility by strike" className="flex flex-col">
          <CardHeader title="Implied volatility by strike" note={`${date} · OTM`}>
            <Legend keys={KEYS} />
          </CardHeader>
          {domain && [...calls, ...puts].some((point) => point.y !== null) ? (
            <LineChart
              label="Implied volatility by strike"
              series={[
                { name: "Calls", color: "call", points: calls },
                { name: "Puts", color: "put", points: puts },
              ]}
              domain={domain}
              mark={mark}
              formatX={strikePrice}
              formatY={percent}
            />
          ) : (
            <Empty>{missing}</Empty>
          )}
        </Card>
        <Card label="Open interest by strike" className="flex flex-col">
          <CardHeader title="Open interest by strike" note={date}>
            <Legend keys={KEYS} />
          </CardHeader>
          {domain && bars.some((bar) => bar.up !== null || bar.down !== null) ? (
            <MirrorBars
              label="Open interest by strike"
              bars={bars}
              up={{ name: "Calls", color: "call" }}
              down={{ name: "Puts", color: "put" }}
              domain={domain}
              mark={mark}
              formatX={strikePrice}
              formatY={count}
            />
          ) : (
            <Empty>{missing}</Empty>
          )}
        </Card>
      </div>
    </div>
  );
}
