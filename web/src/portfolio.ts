// The rows of the bottom tables, with unknown values shown as a dash.
import type { OrderSummary, Position, StrategyGroup } from "./api.gen";
import type { Desk, Tab } from "./desk";
import {
  contractName,
  effectName,
  expiry,
  instructionName,
  known,
  money,
  pnl,
  price,
  strike,
  tifName,
  time,
  title,
  UNKNOWN,
} from "./format";

export interface Column {
  title: string;
  weight: number;
  numeric: boolean;
}

export interface Cell {
  text: string;
  numeric: boolean;
  sort: number | null;
}

export type Line = { key: string; cells: Cell[] } & (
  | { kind: "position"; position: Position }
  | { kind: "group"; group: StrategyGroup }
  | { kind: "order"; order: OrderSummary }
  | { kind: "detail" }
);

const words = (name: string, weight: number): Column => ({ title: name, weight, numeric: false });
const digits = (name: string, weight: number): Column => ({ title: name, weight, numeric: true });

export const columns: Record<Tab, Column[]> = {
  positions: [
    words("Symbol", 1),
    words("Expiry", 1.4),
    digits("Strike", 0.85),
    words("Type", 0.65),
    digits("Qty", 0.65),
    digits("Avg", 0.9),
    digits("Mark", 0.9),
    digits("P/L $", 1.05),
    digits("P/L %", 0.9),
    digits("Δ", 0.6),
    digits("Θ", 0.6),
  ],
  groups: [
    words("Name", 1.5),
    words("Symbol", 1),
    digits("Legs", 0.75),
    words("Opened", 1.65),
    digits("DTE", 0.75),
    digits("Net cost", 1),
    digits("Value", 1),
    digits("P/L $", 1),
    digits("P/L %", 1),
  ],
  open: [
    words("Time", 1.5),
    words("Symbol", 0.9),
    words("Description", 1.35),
    digits("Qty", 0.6),
    digits("Filled", 0.65),
    digits("Limit", 0.95),
    digits("Mid", 0.85),
    words("TIF", 0.55),
    words("Status", 1.15),
  ],
  history: [
    words("Time", 1.5),
    words("Symbol", 0.8),
    words("Description", 1.2),
    digits("Qty", 0.6),
    digits("Limit", 0.9),
    digits("Fill", 0.85),
    words("Status", 1.15),
    words("Order ID", 1.9),
  ],
};

const text = (value: string | null | undefined): Cell => ({
  text: value ?? UNKNOWN,
  numeric: false,
  sort: null,
});

const number = (value: number | null | undefined, format: (value: number) => string): Cell => ({
  text: known(value, format),
  numeric: true,
  sort: value ?? null,
});

const priced = (value: number | null) => number(value, price);
const signedInteger = (value: number) => (value > 0 ? `+${value}` : String(value));
const percent = (value: number | null) =>
  number(value, (v) => `${v >= 0 ? "+" : ""}${v.toFixed(2)}%`);
const decimal = (value: number | null) => number(value, (v) => v.toFixed(2));
const at = (value: number | null): Cell => ({
  ...number(value, (v) => time(v, "short")),
  numeric: false,
});

const positionLine = (position: Position): Line => ({
  key: position.positionId,
  kind: "position",
  position,
  cells: [
    text(position.underlyingSymbol),
    text(expiry(position.contract.expiration.key)),
    number(position.contract.strike, strike),
    text(position.contract.right === "call" ? "C" : "P"),
    number(position.quantity, signedInteger),
    priced(position.averagePrice),
    priced(position.mark),
    number(position.profitLossCents, pnl),
    percent(position.profitLossPercent),
    decimal(position.delta),
    decimal(position.theta),
  ],
});

const groupLine = (group: StrategyGroup): Line => ({
  key: group.groupId,
  kind: "group",
  group,
  cells: [
    text(group.name),
    text(group.symbol),
    number(group.legs.length, String),
    at(group.openedAt),
    number(group.daysToExpiration, String),
    number(group.netCostCents, money),
    number(group.valueCents, money),
    number(group.profitLossCents, pnl),
    percent(group.profitLossPercent),
  ],
});

const groupDetails = (group: StrategyGroup): Line[] =>
  group.legs.map((leg) => ({
    key: `${group.groupId} ${leg.positionId}`,
    kind: "detail",
    cells: [
      text(`↳ ${contractName(leg.contract)}`),
      text(expiry(leg.contract.expiration.key)),
      number(leg.quantity, signedInteger),
      text(null),
      number(leg.contract.expiration.daysToExpiration, String),
      text(null),
      priced(leg.mark),
      number(leg.profitLossCents, pnl),
      percent(leg.profitLossPercent),
    ],
  }));

function orderLine(order: OrderSummary, history: boolean): Line {
  const { ticket } = order;
  const limit = number(ticket.limit.price, (v) => `${price(v)} ${effectName[ticket.limit.effect]}`);
  const status = text(order.rawStatus ?? title(order.status ?? order.submissionState));
  const lead = [
    at(order.enteredAt),
    text(ticket.symbol),
    text(order.strategyType && title(order.strategyType)),
    number(ticket.quantity, String),
  ];
  return {
    key: order.orderId,
    kind: "order",
    order,
    cells: history
      ? [...lead, limit, priced(order.averageFillPrice), status, text(order.orderId)]
      : [
          ...lead,
          number(order.filledQuantity, String),
          limit,
          priced(order.midpoint),
          text(tifName[ticket.timeInForce]),
          status,
        ],
  };
}

const fillDetails = (order: OrderSummary): Line[] =>
  order.fills.map((fill, index) => ({
    key: `${order.orderId} ${fill.fillId ?? index} ${index}`,
    kind: "detail",
    cells: [
      at(fill.filledAt),
      text(fill.symbol),
      text(fill.instruction && instructionName[fill.instruction]),
      number(fill.quantity, String),
      text(null),
      priced(fill.price),
      text("Fill"),
      text(fill.fillId),
    ],
  }));

/** Unknown values sort after known ones. */
function compare(a: Cell, b: Cell): number {
  if (a.sort !== null && b.sort !== null) return a.sort - b.sort;
  if (a.sort !== null) return -1;
  if (b.sort !== null) return 1;
  return a.text.localeCompare(b.text);
}

/** The rows of the current tab, or null before the first load. */
export function lines(desk: Desk): Line[] | null {
  const rows =
    desk.tab === "positions"
      ? desk.positions?.map(positionLine)
      : desk.tab === "groups"
        ? desk.groups?.map(groupLine)
        : desk.tab === "open"
          ? desk.openOrders?.map((order) => orderLine(order, false))
          : desk.history?.map((order) => orderLine(order, true));
  if (!rows) return null;
  const sort = desk.sort;
  if (sort) {
    const direction = sort.ascending ? 1 : -1;
    rows.sort((a, b) => direction * compare(a.cells[sort.column]!, b.cells[sort.column]!));
  }
  return rows.flatMap((line) => {
    if (line.kind === "group" && desk.expanded.has(line.key)) {
      return [line, ...groupDetails(line.group)];
    }
    if (line.kind === "order" && desk.tab === "history" && desk.expanded.has(line.key)) {
      return [line, ...fillDetails(line.order)];
    }
    return [line];
  });
}
