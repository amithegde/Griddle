// Fakes and fixtures for the tests.
import type { Api } from "./api";
import {
  routes,
  type AnalyzePositionResponse,
  type AnalyzeResponse,
  type BatchPreviewRequest,
  type BatchPreviewResponse,
  type HealthResponse,
  type OptionContract,
  type OrderPreviewRequest,
  type OrderPreviewResponse,
  type OrderSummary,
  type PositionOrder,
  type Quote,
  type TokenStatus,
  type TrackedPosition,
} from "./api.gen";
import { Desk } from "./desk";

export const NOW = Date.UTC(2026, 6, 1, 15, 0, 0);

export interface Call {
  method: "GET" | "POST" | "DELETE";
  route: string;
  input: unknown;
}

type Reply = (input: never) => unknown;

export class FakeApi implements Api {
  readonly calls: Call[] = [];
  private readonly replies = new Map<string, Reply>();

  on<T>(method: Call["method"], route: string, reply: (input: T) => unknown): void {
    this.replies.set(`${method} ${route}`, reply as Reply);
  }

  sent(method: Call["method"], route: string): unknown[] {
    return this.calls
      .filter((call) => call.method === method && call.route === route)
      .map((call) => call.input);
  }

  get<T>(route: string, query?: Record<string, string | number>): Promise<T> {
    return this.reply("GET", route, query);
  }

  post<T>(route: string, body: unknown): Promise<T> {
    return this.reply("POST", route, body);
  }

  delete<T>(route: string): Promise<T> {
    return this.reply("DELETE", route, undefined);
  }

  private async reply<T>(method: Call["method"], route: string, input: unknown): Promise<T> {
    this.calls.push({ method, route, input });
    const reply = this.replies.get(`${method} ${route}`);
    if (!reply) throw new Error(`No reply for ${method} ${route}`);
    return (await reply(input as never)) as T;
  }
}

export class MemoryStorage implements Storage {
  private readonly items = new Map<string, string>();
  get length(): number {
    return this.items.size;
  }
  key(index: number): string | null {
    return [...this.items.keys()][index] ?? null;
  }
  getItem(key: string): string | null {
    return this.items.get(key) ?? null;
  }
  setItem(key: string, value: string): void {
    this.items.set(key, value);
  }
  removeItem(key: string): void {
    this.items.delete(key);
  }
  clear(): void {
    this.items.clear();
  }
  dump(): string {
    return JSON.stringify([...this.items]);
  }
}

const key = { date: "2026-07-08", root: "SPXW", settlement: "pm" as const };
export const expiration = { key, settlementAt: null, daysToExpiration: 7 };

export const contract = (strike: number, right: "call" | "put"): OptionContract => ({
  symbol: `SPXW  ${right}${strike}`,
  expiration,
  strike: strike * 10_000,
  right,
  multiplier: 100,
  priceTick: null,
});

export const quote = (symbol: string, over: Partial<Quote> = {}): Quote => ({
  symbol,
  bid: 100_000,
  ask: 110_000,
  last: null,
  mark: 105_000,
  price: 60_000_000,
  change: null,
  changePercent: null,
  impliedVolatility: null,
  delta: null,
  theta: null,
  gamma: null,
  vega: null,
  rho: null,
  volume: null,
  openInterest: null,
  quoteAt: NOW,
  feed: "live",
  ...over,
});

export const health = (over: Partial<HealthResponse> = {}): HealthResponse => ({
  auth: { state: "authorized", accessTokenExpiresAt: null, refreshTokenExpiresAt: null },
  stream: { state: "connected", lastQuoteAt: NOW },
  ...over,
});

export const tokenStatus = (over: Partial<TokenStatus> = {}): TokenStatus => ({
  connectionId: "first",
  connected: true,
  accessIssuedAt: NOW,
  accessExpiresAt: NOW + 1_800_000,
  refreshIssuedAt: NOW,
  refreshExpiresAt: NOW + 604_800_000,
  validUntil: NOW + 1_800_000,
  warnAt: NOW + 1_500_000,
  refreshAvailable: false,
  appCredentials: "none",
  savedCredentials: false,
  savedSession: false,
  savedSessionCleanupPending: false,
  lastRefresh: null,
  signInExpiresAt: null,
  signInError: null,
  autoRefresh: false,
  autoRefreshSeconds: 1_500,
  ...over,
});

const mid = { effect: "debit" as const, price: 105_000 };

export const analysis: AnalyzeResponse = {
  limitPricing: { cashMultiplier: 100, effects: ["debit", "credit", "even"], directionWithoutQuotes: null },
  asOf: NOW,
  frontExpiryAt: null,
  netDebitCents: 105_000,
  maxProfit: { kind: "unbounded" },
  maxLoss: { kind: "finite", cents: 105_000 },
  breakevens: [],
  curves: [],
  strategyType: "single",
  estimated: false,
  averageIvBps: null,
  market: { natural: mid, mid, passive: mid, bid: mid, ask: mid, stale: false },
  legMarks: [105_000],
  limitVsMid: null,
  chanceOfProfit: null,
  greeks: null,
  rangePercent: null,
  table: null,
};

export const order = (over: Partial<OrderSummary> = {}): OrderSummary => ({
  orderId: "order-1",
  brokerOrderId: null,
  enteredAt: NOW,
  strategyType: "single",
  ticket: {
    symbol: "SPX",
    legs: [{ symbol: contract(6000, "call").symbol, quantity: 1, instruction: "buyToOpen" }],
    quantity: 1,
    limit: mid,
    timeInForce: "day",
  },
  tradeMode: "paper",
  positionId: null,
  strategyId: null,
  orderRole: null,
  imported: false,
  schwabStrategyType: null,
  brokerOrderType: null,
  brokerDuration: null,
  brokerPrice: null,
  submissionState: "paper",
  status: null,
  rawStatus: null,
  statusMessage: null,
  filledQuantity: null,
  remainingQuantity: null,
  midpoint: null,
  averageFillPrice: null,
  legMarks: [],
  fills: [],
  cancelable: false,
  ...over,
});

/** A position that has filled nothing. */
export const position = (over: Partial<TrackedPosition> = {}): TrackedPosition => ({
  positionId: "pos_fixture",
  strategyId: "strat_fixture",
  name: "Fixture position",
  symbol: "SPX",
  mode: "paper",
  createdAt: NOW,
  state: "pending",
  contracts: [],
  orders: [],
  closingOrders: [],
  summary: {
    strategyType: null, units: null, entryDebitCents: null, exitCreditCents: null, valueCents: null,
    profitLossCents: null, profitLossPercent: null, maxProfit: null, maxLoss: null, delta: null,
    theta: null, openedAt: null, closedAt: null, daysInTrade: null, daysToExpiration: null,
    markedAt: null, markFeed: null,
  },
  ...over,
});

/** A position that bought one 6000 call and still holds it. */
export function heldPosition(over: Partial<TrackedPosition> = {}): TrackedPosition {
  const bought = contract(6000, "call");
  const closingLeg = { symbol: bought.symbol, quantity: 1, instruction: "sellToClose" as const };
  const opening: PositionOrder = {
    role: "opening",
    order: order({
      orderId: "order-open", status: "filled", positionId: "pos_fixture", orderRole: "opening",
      filledQuantity: 1, averageFillPrice: 105_000,
    }),
    filledUnits: 1,
    netDebitCents: 105_000,
    filledAt: NOW,
    legPrices: [{ price: 105_000, estimated: false }],
    closingLegs: [closingLeg],
  };
  return position({
    state: "open",
    contracts: [{ symbol: bought.symbol, quantity: 1, contract: bought, expired: false, closingLeg }],
    orders: [opening],
    closingOrders: [[closingLeg]],
    summary: {
      ...position().summary, strategyType: "single", units: 1, entryDebitCents: 105_000,
      valueCents: 120_000, profitLossCents: 15_000, profitLossPercent: 14.3, openedAt: NOW,
      maxLoss: { kind: "finite", cents: 105_000 }, daysInTrade: 0, daysToExpiration: 7,
    },
    ...over,
  });
}

/** Lets every queued reply and the requests that follow it finish. */
export const flush = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

export function workspace(storage = new MemoryStorage()) {
  const api = new FakeApi();
  const time = { wall: NOW, monotonic: 0 };
  const state = { health: health(), token: tokenStatus(), feed: "live" as Quote["feed"] };
  api.on("GET", routes.HEALTH, () => state.health);
  api.on("GET", routes.TOKEN, () => state.token);
  api.on("GET", routes.SCHWAB_ACCOUNTS, () => ({ accounts: [], defaultId: null, locked: false }));
  api.on("GET", routes.EXPIRATIONS, () => ({ symbol: "SPX", expirations: [expiration] }));
  api.on("GET", routes.OPTION_CHAIN, () => ({
    symbol: "SPX",
    expiration,
    capturedAt: NOW,
    underlyingQuote: quote("SPX", { feed: state.feed }),
    contracts: [5995, 6000, 6005].flatMap((strike) =>
      (["call", "put"] as const).map((right) => ({
        contract: contract(strike, right),
        quote: null,
      })),
    ),
  }));
  api.on<{ symbols: string }>("GET", routes.QUOTES, ({ symbols }) => ({
    capturedAt: NOW,
    quotes: symbols.split(",").map((symbol) => quote(symbol, { feed: state.feed })),
    unavailableSymbols: [],
  }));
  api.on("GET", routes.ORDER_HISTORY, () => ({ orders: [] }));
  api.on("GET", routes.STRATEGIES, () => [{ strategyId: "strat_fixture", name: "Fixture strategy" }]);
  api.on("GET", routes.TRACKED_POSITIONS, () => []);
  api.on("POST", routes.ANALYZE, () => analysis);
  api.on("POST", routes.ANALYZE_POSITION, (): AnalyzePositionResponse => ({
    view: "current", views: ["current"], contracts: [], analysis, closedProfitLossCents: null, warnings: [],
  }));
  api.on("POST", routes.ANALYZE_BATCH, () => ({ ...analysis, market: null, netDebitCents: 210_000 }));
  const previewed = ({ ticket, trade }: OrderPreviewRequest): OrderPreviewResponse => ({
    previewId: "preview-1",
    createdAt: time.wall,
    expiresAt: time.wall + 60_000,
    reviewExpiresAt: time.wall + 30_000,
    trade,
    ...(trade.mode === "live" ? { accountLastFour: "1234" } : {}),
    schwabStrategyType: "NONE",
    ticket,
    strategyType: "single",
    netDebitCents: 105_000,
    feesCents: null,
    buyingPowerChangeCents: null,
    maxProfit: null,
    maxLoss: null,
    estimated: false,
    warnings: ["Limit is below the market."],
  });
  api.on("POST", routes.ORDER_PREVIEW, previewed);
  api.on<BatchPreviewRequest>("POST", routes.BATCH_PREVIEW, ({ tickets, ...trade }): BatchPreviewResponse => ({
    batchId: "batch-1",
    createdAt: time.wall,
    expiresAt: time.wall + 60_000,
    reviewExpiresAt: time.wall + 30_000,
    orders: tickets.map((ticket, index) => ({
      ...previewed({ ticket, trade: { ...trade, role: "opening" } }),
      previewId: `preview-${index + 1}`,
    })),
    netDebitCents: 210_000,
    maxProfit: null,
    maxLoss: null,
    estimated: false,
    warnings: ["Orders fill separately."],
  }));
  api.on("POST", routes.ORDER_SUBMIT, () => ({ order: order() }));
  const desk = new Desk(api, storage, {
    wall: () => time.wall,
    monotonic: () => time.monotonic,
  });
  return { api, desk, storage, time, state };
}

export type Workspace = ReturnType<typeof workspace>;

/** A connected desk with one priced leg, ready for review. */
export async function ready(storage = new MemoryStorage()): Promise<Workspace> {
  const setup = workspace(storage);
  await setup.desk.poll();
  await flush();
  setup.desk.addLeg(contract(6000, "call"), "buyToOpen");
  setup.desk.setTrade({ ...setup.desk.trade, strategyId: "strat_fixture" });
  await analyze(setup);
  return setup;
}

export async function analyze({ desk, time }: Workspace): Promise<void> {
  time.monotonic += 200;
  desk.tick();
  await flush();
}
