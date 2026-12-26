// The workspace state and every rule about when an order may be reviewed,
// submitted or canceled. Views read it and call its actions.
import { HostError, type Api } from "./api";
import {
  routes,
  type AddAppRequest,
  type AnalyzePositionRequest,
  type AnalyzePositionResponse,
  type AnalyzeRequest,
  type AnalyzeResponse,
  type AutoRefreshRequest,
  type CancelOrderResponse,
  type CancellationState,
  type Expiration,
  type ExpirationKey,
  type ExpirationsResponse,
  type ExportTokenResponse,
  type FeedStatus,
  type HealthResponse,
  type Instruction,
  type LimitPricing,
  type OptionChainResponse,
  type OptionContract,
  type OrderHistoryResponse,
  type OrderExecution,
  type OrderLeg,
  type OrderLimit,
  type OrderPreviewResponse,
  type OrderSummary,
  type OrderTicket,
  type PackageMarket,
  type PositionContract,
  type PositionView,
  type PriceEffect,
  type Quote,
  type QuotesResponse,
  type RollPositionRequest,
  type RollPositionResponse,
  type SetTokenRequest,
  type SignInRequest,
  type SignInResponse,
  type SubmitOrderResponse,
  type TableSize,
  type TimeInForce,
  type TokenStatus,
  type TrackedPosition,
  type TradeIntent,
} from "./api.gen";
import { legTitle, limitPrice, marketDate, parsePrice, parseQuantity, symbolName, time, title } from "./format";
import { JobsBoard } from "./jobs";
import type { Measure } from "./measure";
import type { Pick } from "./strategies";

const POLL_MS = 3_000;
const ANALYSIS_DEBOUNCE_MS = 100;
const CANCEL_TONES: Record<CancellationState, Notice["tone"]> = {
  confirmed: "pos",
  pending: "info",
  rejected: "neg",
  unknown: "warn",
};
/** Marks a submission whose outcome this browser has not seen. */
const SENDING_PREFIX = "griddle.sending.";
const UNKNOWN_CANCEL = "Cancel status unknown. Check your orders at Schwab.";
const newTrade = (): TradeIntent => ({
  mode: "paper", role: null, strategyId: null, positionId: null,
});

export interface Leg {
  /** Stays with the leg through every change to it. */
  id: number;
  contract: OptionContract;
  order: OrderLeg;
  /** Left out of the analysis and the order, but kept in the builder. */
  excluded?: boolean;
  /** How many contracts closing or rolling each order put here, until the leg is edited. */
  shares?: Record<string, number>;
}

export type LimitUnit = "cash" | "points";

/** A result or refusal to show until it is dismissed. */
export interface Notice {
  text: string;
  /** Done, under way, refused or uncertain, failed. */
  tone: "pos" | "info" | "warn" | "neg";
}

export type View = "builder" | "chain";
export type PayoffMode = "graph" | "table";

/** A ticket's work in progress. One is kept for each position, and one for no position. */
interface Draft {
  trade: TradeIntent;
  symbol: string;
  enteredSymbol: string;
  activeExpiry: ExpirationKey | null;
  legs: Leg[];
  scenario: Scenario;
  quantityText: string;
  limitText: string;
  /** What `limitText` is in. */
  limitUnit: LimitUnit;
  limitEdited: boolean;
  manualEffect: PriceEffect | null;
  timeInForce: TimeInForce;
  orderExecution: OrderExecution;
}

/** The last analysis received, kept on screen while the next one loads. */
export interface Shown {
  analysis: AnalyzeResponse;
  pending: boolean;
}

const MAX_LEGS = 4;
const DUPLICATE = "Another leg already has that contract and side.";

export const keyId = (key: ExpirationKey): string => `${key.date} ${key.root} ${key.settlement}`;

export interface StrikeRow {
  strike: number;
  call?: OptionChainResponse["contracts"][number];
  put?: OptionChainResponse["contracts"][number];
}

function strikeRows(contracts: OptionChainResponse["contracts"]): StrikeRow[] {
  const rows = new Map<number, StrikeRow>();
  for (const entry of contracts) {
    const { strike, right } = entry.contract;
    const row = rows.get(strike) ?? { strike };
    row[right] = entry;
    rows.set(strike, row);
  }
  return [...rows.values()].sort((a, b) => a.strike - b.strike);
}

export interface ChainSnapshot {
  rows: StrikeRow[];
  capturedAt: number;
  spot: number | null;
}

export type TicketState =
  | { kind: "editing" }
  | { kind: "previewing" }
  | {
      kind: "review";
      preview: OrderPreviewResponse;
      requested: string;
      received: number;
      idempotencyKey: string;
    }
  | { kind: "sending" }
  | {
      kind: "result";
      order: OrderSummary;
      idempotencyKey: string;
      /** The position the order was booked in, which it may have created. */
      positionId: string | null;
    }
  | { kind: "unknown" };

export type Confirmation =
  | { kind: "symbol"; symbol: string }
  | { kind: "cancel"; orderId: string; order?: OrderSummary; refresh?: () => void }
  | { kind: "legQuantity"; index: number }
  | { kind: "reconciled" }
  | { kind: "leaveOrder"; orderId: string }
  | { kind: "pauseTracking" }
  | { kind: "replaceTicket"; apply: () => void };

export interface Scenario {
  /** Percent of the way to the earliest expiry. null is now. */
  date: number | null;
  /** Percent either side of spot. null is the host's fit. */
  range: number | null;
  /** Multiplier on every leg's IV. null is 1. */
  iv: number | null;
}

export interface Clock {
  wall(): number;
  monotonic(): number;
}

const systemClock: Clock = { wall: () => Date.now(), monotonic: () => performance.now() };

export function sameKey(a: ExpirationKey | null, b: ExpirationKey | null): boolean {
  return !!a && !!b && a.date === b.date && a.root === b.root && a.settlement === b.settlement;
}

/** Date, then AM before PM, then root. */
export function compareKeys(a: ExpirationKey, b: ExpirationKey): number {
  return (
    a.date.localeCompare(b.date) ||
    Number(a.settlement === "pm") - Number(b.settlement === "pm") ||
    a.root.localeCompare(b.root)
  );
}

export const isBuy = (instruction: Instruction): boolean =>
  instruction === "buyToOpen" || instruction === "buyToClose";

const flipped: Record<Instruction, Instruction> = {
  buyToOpen: "sellToOpen",
  sellToOpen: "buyToOpen",
  buyToClose: "sellToClose",
  sellToClose: "buyToClose",
};

export class Desk {
  /** Its position is the one the builder works on. Only opening a draft changes it. */
  trade = newTrade();
  health: HealthResponse | null = null;
  connectionError: string | null = null;
  token: TokenStatus | null = null;
  /** `token` is the last one read, and may no longer be true. */
  tokenUnknown = false;

  symbol = "SPX";
  symbolInput = "SPX";
  private enteredSymbol = "SPX";
  expirations: Expiration[] | null = null;
  /** The ET date `expirations` was read on. */
  private expirationsDate = "";
  activeExpiry: ExpirationKey | null = null;
  /** Strike rows of every expiry loaded for this symbol, token and ET date. */
  private readonly chains = new Map<string, StrikeRow[]>();
  private chainEpoch = 0;
  private legChainBusy = false;
  private wantedChains: ExpirationKey[] = [];
  private readonly chainErrors = new Map<string, string>();
  /** Changes when the chain view should start over. */
  marketView = 0;
  marketError: string | null = null;
  underlying: Quote | null = null;
  quotes: Quote[] = [];
  view: View = "builder";
  payoffMode: PayoffMode = "graph";
  measure: Measure = "pl";
  private tableSize: TableSize | null = null;

  legs: Leg[] = [];
  private nextLegId = 1;
  /** The next expiry click moves the selected leg. */
  selectedLeg: number | null = null;
  /** The last sign-in started here. Its page's address is only held in memory. */
  private started: SignInResponse | null = null;
  /** Leg ids waiting for the chain of their new expiry. Ids are never reused. */
  private readonly moves = new Map<number, ExpirationKey>();

  analysis: AnalyzeResponse | null = null;
  /** Only for display: `analysis` alone may inform the ticket. */
  private kept: AnalyzeResponse | null = null;
  /** Changes when `kept` no longer describes anything on screen. */
  private displayEpoch = 0;
  analysisError: string | null = null;
  scenario: Scenario = { date: null, range: null, iv: null };
  packageMarket: PackageMarket | null = null;

  quantityText = "1";
  limitText = "";
  limitEdited = false;
  private preferredLimitUnit: LimitUnit = "cash";
  limitPricing: LimitPricing | null = null;
  /** null while the limit follows the host midpoint. */
  manualEffect: PriceEffect | null = null;
  timeInForce: TimeInForce = "day";
  orderExecution: OrderExecution = "limit";
  ticket: TicketState = { kind: "editing" };
  ticketNote: string | null = null;

  confirmation: Confirmation | null = null;
  private canceling = false;
  /** The legs of a roll are being asked for. */
  rolling = false;
  /** The drafts of the other positions, and the one for no position, by position. */
  private readonly drafts = new Map<string | null, Draft>();
  /** The builder's position as last read. Its orders are not part of the draft. */
  position: TrackedPosition | null = null;
  positionError: string | null = null;
  /** The payoff the user asked for. null is the host's choice. */
  private wantedView: PositionView | null = null;
  /** Whether `wantedView` was chosen with legs in the draft. */
  private viewDrafting = false;
  /** The last payoff of the position with the draft. */
  valuation: AnalyzePositionResponse | null = null;
  private valuationCurrent = false;
  valuationError: string | null = null;
  private valuationBusy = false;
  private valuationDue: number | null = null;
  private valuationGeneration = 0;
  private positionBusy = false;
  notice: Notice | null = null;

  private healthBusy = false;
  private marketBusy = false;
  private quoteBusy = false;
  private resultBusy = false;
  analysisBusy = false;
  private lastPoll: number | null = null;
  private analysisDue: number | null = null;
  private lastSecond = 0;
  // Responses to requests made under an older generation are dropped.
  private marketGeneration = 0;
  private analysisGeneration = 0;
  private ticketGeneration = 0;
  private accountGeneration = 0;
  private tokenGeneration = 0;

  readonly jobs: JobsBoard;

  private version = 0;
  private listeners = new Set<() => void>();

  constructor(
    readonly api: Api,
    private readonly storage: Storage,
    private readonly clock: Clock = systemClock,
  ) {
    this.jobs = new JobsBoard(api, () => this.changed());
    if (this.pendingSends().length > 0) this.ticket = { kind: "unknown" };
  }

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  getVersion = (): number => this.version;

  private changed(): void {
    this.version += 1;
    for (const listener of this.listeners) listener();
  }

  now(): number {
    return this.clock.wall();
  }

  // Polling

  /** Called several times a second. */
  tick(): void {
    this.checkReview();
    const now = this.clock.monotonic();
    if (this.lastPoll === null || now - this.lastPoll >= POLL_MS) void this.poll();
    if (this.analysisDue !== null && now >= this.analysisDue) void this.pollAnalysis();
    if (this.valuationDue !== null && now >= this.valuationDue) void this.pollValuation();
    this.jobs.tick(now);
    const second = Math.floor(this.clock.wall() / 1000);
    if (second !== this.lastSecond) {
      this.lastSecond = second;
      this.changed();
    }
  }

  async poll(): Promise<void> {
    if (this.healthBusy) return;
    this.lastPoll = this.clock.monotonic();
    this.healthBusy = true;
    try {
      const health = await this.api.get<HealthResponse>(routes.HEALTH);
      const generation = this.tokenGeneration;
      // The host answered health, so a failing token status does not make it offline.
      const token = await this.api.get<TokenStatus>(routes.TOKEN).catch(() => null);
      this.health = health;
      this.connectionError = null;
      // A status read before a token change must not undo it.
      if (generation === this.tokenGeneration) {
        this.tokenUnknown = token === null;
        if (token) this.applyToken(token);
      }
      void this.pollMarket();
      void this.pollLegChains();
      void this.pollQuotes();
      void this.pollResult();
      void this.pollPosition();
      if (this.includedLegs.length > 0 && !this.analysisBusy) {
        this.analysisDue ??= this.clock.monotonic();
      }
      if (this.trade.positionId && !this.valuationBusy) {
        this.valuationDue ??= this.clock.monotonic();
      }
    } catch (error) {
      this.health = null;
      this.tokenUnknown = true;
      this.connectionError = message(error);
      this.packageMarket = null;
      this.underlying = null;
      this.quotes = [];
    } finally {
      this.healthBusy = false;
      this.checkReview();
      this.changed();
    }
  }

  /** Everything read with an earlier token is discarded. */
  applyToken(token: TokenStatus): void {
    const previous = this.token?.connectionId;
    this.token = token;
    if (previous !== undefined && previous !== token.connectionId) {
      // A question asked about the earlier account no longer applies.
      this.confirmation = null;
      this.invalidateReview("The Schwab token changed.");
      this.accountGeneration += 1;
      this.expirations = null;
      this.activeExpiry = null;
      this.resetMarket();
      this.clearShown();
      this.legsChanged("The Schwab token changed.");
    }
    this.changed();
  }

  /** Sends a pasted token. Returns why it was refused, or null. */
  setToken(request: SetTokenRequest): Promise<string | null> {
    return this.changeToken(this.api.post<TokenStatus>(routes.TOKEN, request));
  }

  /** The connected token's JSON, handed to the caller and not kept here. */
  async exportToken(): Promise<{ token: string } | { error: string }> {
    try {
      return await this.api.post<ExportTokenResponse>(routes.TOKEN_EXPORT, {});
    } catch (error) {
      return { error: message(error) };
    }
  }

  invalidateToken(): Promise<string | null> {
    return this.changeToken(this.api.delete<TokenStatus>(routes.TOKEN));
  }

  /** Starts a sign-in and returns Schwab's page for the caller to open. */
  async signIn(request: SignInRequest): Promise<{ url: string } | { error: string }> {
    try {
      const started = await this.api.post<SignInResponse>(routes.SIGN_IN, request);
      this.started = started;
      this.changed();
      void this.poll();
      return { url: started.authorizeUrl };
    } catch (error) {
      return { error: message(error) };
    }
  }

  /** Schwab's page for the attempt started here, while the host says it is pending. */
  get signInPage(): string | null {
    const pending = this.token?.signInExpiresAt;
    return this.started && this.started.expiresAt === pending ? this.started.authorizeUrl : null;
  }

  completeSignIn(redirectUrl: string): Promise<string | null> {
    return this.changeToken(
      this.api.post<TokenStatus>(routes.SIGN_IN_REDIRECT, { redirectUrl }),
    );
  }

  /** Renews the connected token with the app key and secret. */
  addApp(request: AddAppRequest): Promise<string | null> {
    return this.changeToken(this.api.post<TokenStatus>(routes.TOKEN_APP, request));
  }

  forgetCredentials(): Promise<string | null> {
    return this.changeToken(this.api.delete<TokenStatus>(routes.SCHWAB_CREDENTIALS));
  }

  /** The host stores this setting and acts on it. */
  setAutoRefresh(enabled: boolean): Promise<string | null> {
    const request: AutoRefreshRequest = { enabled };
    return this.changeToken(this.api.post<TokenStatus>(routes.TOKEN_AUTO_REFRESH, request));
  }

  private async changeToken(change: Promise<TokenStatus>): Promise<string | null> {
    try {
      const status = await change;
      this.tokenGeneration += 1;
      this.tokenUnknown = false;
      this.applyToken(status);
      void this.poll();
      return null;
    } catch (error) {
      return message(error);
    }
  }

  private resetMarket(): void {
    this.underlying = null;
    this.quotes = [];
    this.forgetChains();
    this.resetChain();
  }

  private forgetChains(): void {
    this.chains.clear();
    this.chainErrors.clear();
    this.chainEpoch += 1;
  }

  /** Keeps the strikes listed, but not quotes that may be old. */
  private forgetChainQuotes(key: ExpirationKey): void {
    const rows = this.chains.get(keyId(key));
    if (!rows) return;
    const bare = (entry: StrikeRow["call"]) => entry && { ...entry, quote: null };
    this.chains.set(
      keyId(key),
      rows.map((row) => ({ ...row, call: bare(row.call), put: bare(row.put) })),
    );
  }

  /** Starts the chain view over; spot, leg quotes and loaded chains still apply. */
  private resetChain(): void {
    this.marketError = null;
    this.marketGeneration += 1;
    this.marketView += 1;
  }

  private async pollMarket(): Promise<void> {
    if (!this.health || this.marketBusy) return;
    const symbol = this.symbol;
    const generation = this.marketGeneration;
    const expiration = this.activeExpiry;
    // Day counts, and which expiries exist, change at midnight ET.
    const date = marketDate(this.clock.wall());
    const outdated = this.expirations === null || this.expirationsDate !== date;
    if (!outdated && !expiration) return;
    this.marketBusy = true;
    let again = false;
    try {
      if (outdated) {
        const data = await this.api.get<ExpirationsResponse>(routes.EXPIRATIONS, { symbol });
        if (generation === this.marketGeneration) {
          const rolled = this.expirations !== null;
          // Day counts and listed contracts change with the ET date.
          if (rolled) this.forgetChains();
          this.expirations = [...data.expirations].sort((a, b) => compareKeys(a.key, b.key));
          this.expirationsDate = date;
          const listed = this.expirations.some((item) => sameKey(item.key, this.activeExpiry));
          if (this.activeExpiry && !listed) {
            // The selected expiry has passed.
            this.activeExpiry = null;
            this.resetChain();
          }
          this.activeExpiry ??= this.expirations[0]?.key ?? null;
          this.symbol = data.symbol;
          this.marketError = null;
          again = true;
        }
      } else if (expiration) {
        const data = await this.api.get<OptionChainResponse>(routes.OPTION_CHAIN, {
          symbol,
          ...expiration,
        });
        if (generation === this.marketGeneration) {
          this.marketError = null;
          this.applyChain(expiration, data);
        }
      }
    } catch (error) {
      if (generation === this.marketGeneration) {
        this.marketError = message(error);
        if (expiration) this.forgetChainQuotes(expiration);
      }
    } finally {
      this.marketBusy = false;
      this.changed();
    }
    if (again || generation !== this.marketGeneration) {
      await this.pollMarket();
      void this.pollQuotes();
    }
  }

  private applyChain(key: ExpirationKey, data: OptionChainResponse): void {
    this.chainErrors.delete(keyId(key));
    this.chains.set(keyId(key), strikeRows(data.contracts));
    this.underlying ??= data.underlyingQuote;
    for (const [id, target] of this.moves) {
      if (sameKey(target, key)) this.applyMove(id, target);
    }
  }

  /** The next expiry that a leg or the strategy dialog needs. The active one is polled apart. */
  private missingChain(tried: Set<string>): ExpirationKey | undefined {
    if (!this.health || !this.expirations) return undefined;
    const keys = this.legs.flatMap((leg) => {
      const target = this.moves.get(leg.id);
      return [leg.contract.expiration.key, ...(target ? [target] : [])];
    });
    return [...keys, ...this.wantedChains].find((key) => {
      const id = keyId(key);
      return !sameKey(key, this.activeExpiry) && !this.chains.has(id) && !tried.has(id);
    });
  }

  private async pollLegChains(): Promise<void> {
    if (this.legChainBusy) return;
    this.legChainBusy = true;
    // One that fails waits for the next poll; the active chain is unaffected.
    const tried = new Set<string>();
    for (let key = this.missingChain(tried); key; key = this.missingChain(tried)) {
      const epoch = this.chainEpoch;
      tried.add(keyId(key));
      let data: OptionChainResponse | null = null;
      let failure = "";
      try {
        data = await this.api.get<OptionChainResponse>(routes.OPTION_CHAIN, {
          symbol: this.symbol,
          ...key,
        });
      } catch (error) {
        failure = message(error);
      }
      if (epoch !== this.chainEpoch) {
        tried.clear();
        continue;
      }
      if (data) this.applyChain(key, data);
      else this.chainErrors.set(keyId(key), failure);
      this.changed();
    }
    this.legChainBusy = false;
  }

  /** Keeps these expiries' strikes loaded besides the legs' and the active one's. */
  wantChains(keys: ExpirationKey[]): void {
    this.wantedChains = keys;
    void this.pollLegChains();
  }

  hasChain(key: ExpirationKey): boolean {
    return this.chains.has(keyId(key));
  }

  /** Why an expiry's strikes last failed to load, while they are missing. */
  chainError(key: ExpirationKey): string | null {
    if (sameKey(key, this.activeExpiry)) return this.marketError;
    return this.chainErrors.get(keyId(key)) ?? null;
  }

  /** Reads a fresh chain for a strike decision that must stay steady across polls. */
  async readChainSnapshot(key: ExpirationKey): Promise<ChainSnapshot | string> {
    const epoch = this.chainEpoch;
    try {
      const data = await this.api.get<OptionChainResponse>(routes.OPTION_CHAIN, {
        symbol: this.symbol,
        ...key,
      });
      if (epoch !== this.chainEpoch) return "The option chain changed. Refresh deltas to try again.";
      return {
        rows: strikeRows(data.contracts),
        capturedAt: data.capturedAt,
        spot: data.underlyingQuote?.price ?? null,
      };
    } catch (error) {
      return message(error);
    }
  }

  private async pollQuotes(): Promise<void> {
    if (!this.health || this.quoteBusy) return;
    this.quoteBusy = true;
    const symbol = this.symbol;
    const generation = this.marketGeneration;
    const symbols = [
      ...new Set([
        symbol,
        ...this.legs.map((leg) => leg.order.symbol),
        ...this.holdings.filter((held) => !held.expired).map((held) => held.symbol),
      ]),
    ].join(",");
    let again = false;
    try {
      const data = await this.api.get<QuotesResponse>(routes.QUOTES, { symbols });
      again = !this.health || this.symbol !== symbol || generation !== this.marketGeneration;
      if (!again) {
        this.underlying =
          data.quotes.find((quote) => quote.symbol.toUpperCase() === symbol.toUpperCase()) ?? null;
        this.quotes = data.quotes;
      }
    } catch {
      if (generation === this.marketGeneration) {
        this.underlying = null;
        this.quotes = [];
      }
    } finally {
      this.quoteBusy = false;
      this.checkReview();
      this.changed();
    }
    if (again) await this.pollQuotes();
  }

  /** Follows the sent order while the ticket shows it. */
  private async pollResult(): Promise<void> {
    if (!this.health || this.resultBusy || this.ticket.kind !== "result") return;
    this.resultBusy = true;
    const generation = this.accountGeneration;
    try {
      const data = await this.api.get<OrderHistoryResponse>(routes.ORDER_HISTORY, { limit: 100 });
      if (generation === this.accountGeneration) this.updateResult(data.orders);
    } catch {
      // The status shown is the last one known; the next poll tries again.
    }
    this.resultBusy = false;
    this.changed();
  }

  /** An analysis is running or due. */
  get analysisWaiting(): boolean {
    if (this.trade.positionId) return this.valuationBusy || this.valuationDue !== null;
    return this.analysisBusy || this.analysisDue !== null;
  }

  get marketLoading(): boolean {
    return this.marketBusy;
  }

  private updateResult(orders: OrderSummary[]): void {
    if (this.ticket.kind !== "result") return;
    const { order, idempotencyKey, positionId } = this.ticket;
    const next = orders.find((candidate) => candidate.orderId === order.orderId);
    if (!next) return;
    this.showResult(next, idempotencyKey, next.positionId ?? positionId);
    // The question says the order is open.
    if (this.confirmation?.kind === "leaveOrder" && !isOpen(next)) this.confirmation = null;
  }

  // Market selection

  get spot(): number | null {
    return this.underlying?.price ?? null;
  }

  get feed(): FeedStatus {
    if (!this.health) return "offline";
    return this.underlying?.feed ?? "unknown";
  }

  get tradingFeed(): boolean {
    return this.feed === "live" || this.feed === "delayed";
  }

  /** Whether the quotes of the underlying or of a leg are old, as with the market closed. */
  get quotesOld(): boolean {
    return this.feed === "stale" || this.packageMarket?.stale === true;
  }

  /**
   * Old quotes cannot price an order. They do not stand in the way of a limit
   * the user has set.
   */
  get quotesSuffice(): boolean {
    if (this.quotesOld) return this.orderExecution === "limit" && this.limitEdited;
    return this.tradingFeed;
  }

  /** The active expiry's strike rows. */
  get chain(): StrikeRow[] {
    return this.chainFor(this.activeExpiry);
  }

  chainFor(key: ExpirationKey | null): StrikeRow[] {
    return (key && this.chains.get(keyId(key))) || [];
  }

  get includedLegs(): Leg[] {
    return this.legs.filter((leg) => !leg.excluded);
  }

  /** What the chart and the figures describe: the position with its draft, else the draft. */
  get shown(): Shown | null {
    if (this.trade.positionId) {
      const analysis = this.valuation?.analysis;
      return analysis ? { analysis, pending: !this.valuationCurrent } : null;
    }
    return this.kept && { analysis: this.kept, pending: this.analysis === null };
  }

  /** Whether there is anything to chart. */
  get charting(): boolean {
    if (!this.trade.positionId) return this.includedLegs.length > 0;
    return this.shown !== null || this.valuationDraft !== null || this.holdings.length > 0;
  }

  /** Why nothing is charted, when the host said so. */
  get shownError(): string | null {
    return this.trade.positionId ? this.valuationError : this.analysisError;
  }

  /** The contracts the builder's position still holds. */
  get holdings(): PositionContract[] {
    return this.position?.contracts ?? [];
  }

  legIndex(id: number): number {
    return this.legs.findIndex((leg) => leg.id === id);
  }

  get builderLocked(): boolean {
    return this.ticket.kind === "sending";
  }

  quote(symbol: string): Quote | undefined {
    return this.quotes.find((quote) => quote.symbol === symbol);
  }

  /** The place of an expiry among those of the legs and the holdings, nearest first. */
  expiryIndex(key: ExpirationKey): number | null {
    const keys = [
      ...this.legs.map((leg) => leg.contract.expiration.key),
      ...this.holdings.flatMap((held) => (held.contract ? [held.contract.expiration.key] : [])),
    ]
      .sort(compareKeys)
      .filter((each, index, all) => index === 0 || !sameKey(each, all[index - 1] ?? null));
    const index = keys.findIndex((candidate) => sameKey(candidate, key));
    return index < 0 ? null : index;
  }

  setSymbolInput(text: string): void {
    this.symbolInput = text;
    this.changed();
  }

  loadSymbol(): void {
    // A position keeps its symbol.
    if (this.builderLocked || this.trade.positionId) return;
    const symbol = this.symbolInput.trim();
    if (!symbol) return;
    // An index is one symbol, however it is typed.
    const same = (other: string) => symbolName(other) === symbolName(symbol);
    if (same(this.symbol) || same(this.enteredSymbol)) {
      this.symbolInput = symbolName(symbol);
      this.changed();
      void this.poll();
    } else if (this.legs.length === 0) {
      this.changeSymbol(symbol);
    } else {
      this.confirmation = { kind: "symbol", symbol };
      this.changed();
    }
  }

  private changeSymbol(symbol: string): void {
    this.trade = newTrade();
    this.enteredSymbol = symbol;
    this.setMarket(symbol);
    this.clearShown();
    this.legs = [];
    this.selectedLeg = null;
    this.scenario = { date: null, range: null, iv: null };
    this.orderExecution = "limit";
    this.legsChanged("The symbol changed.");
    void this.pollMarket();
    void this.pollQuotes();
  }

  /** Reads another symbol's market from the start. */
  private setMarket(symbol: string): void {
    this.symbol = symbol;
    this.symbolInput = symbolName(symbol);
    this.expirations = null;
    this.activeExpiry = null;
    this.resetMarket();
  }

  /** Moves the selected leg there, and makes it the expiry for new legs. */
  selectExpiry(key: ExpirationKey): void {
    const index = this.selectedLeg;
    const leg = index === null ? undefined : this.legs[index];
    const moving = leg && !sameKey(leg.contract.expiration.key, key) ? leg : null;
    // A second choice for the leg replaces the first.
    if (leg && !this.builderLocked) this.moves.delete(leg.id);
    if (this.builderLocked || (!moving && sameKey(this.activeExpiry, key))) return;
    if (!sameKey(this.activeExpiry, key)) {
      this.activeExpiry = key;
      this.resetChain();
      this.forgetChainQuotes(key);
    }
    if (moving) {
      if (this.chains.has(keyId(key))) this.applyMove(moving.id, key);
      else this.moves.set(moving.id, key);
    }
    this.checkReview();
    this.changed();
    void this.pollMarket();
  }

  /** A leg is waiting for the chain of its new expiry. */
  private get moving(): boolean {
    return this.legs.some((leg) => this.moves.has(leg.id));
  }

  /** Keeps the strike and type the leg has now, which may have changed meanwhile. */
  private applyMove(id: number, key: ExpirationKey): void {
    this.moves.delete(id);
    const index = this.legIndex(id);
    const leg = this.legs[index];
    if (!leg || this.ticket.kind === "sending") return;
    const { strike, right } = leg.contract;
    const row = this.chainFor(key).find((each) => each.strike === strike);
    const target = row?.[right]?.contract;
    if (!target) {
      this.notice = {
        text: "That strike is unavailable for the selected expiration.",
        tone: "warn",
      };
    } else if (this.changeContract(index, target, "The leg expiration changed.")) {
      void this.pollQuotes();
    }
  }

  /** Moves the leg chosen in the menu, even if another leg was selected. */
  selectLegExpiry(index: number, key: ExpirationKey): void {
    if (this.builderLocked || !this.legs[index]) return;
    this.selectLeg(index);
    this.selectExpiry(key);
  }

  stepExpiry(by: -1 | 1): void {
    const index =
      this.expirations?.findIndex((item) => sameKey(item.key, this.activeExpiry)) ?? -1;
    const next = index < 0 ? undefined : this.expirations?.[index + by];
    if (next) this.selectExpiry(next.key);
  }

  setView(view: View): void {
    this.view = view;
    this.refreshAnalysis();
    this.changed();
  }

  setPayoffMode(mode: PayoffMode): void {
    this.payoffMode = mode;
    this.refreshAnalysis();
    this.changed();
  }

  setMeasure(measure: Measure): void {
    this.measure = measure;
    this.changed();
  }

  /** The size the payoff table has room for. */
  setTableSize(size: TableSize): void {
    if (this.tableSize?.rows === size.rows && this.tableSize.columns === size.columns) return;
    this.tableSize = size;
    if (this.payoffMode === "table") this.refreshAnalysis();
  }

  // Legs

  /**
   * The instruction that trades `symbol` on that side: the host's closing one
   * when the position holds the other side, and otherwise an opening one.
   */
  private instructionFor(symbol: string, buy: boolean): Instruction {
    const closing = this.holdings.find((held) => held.symbol === symbol)?.closingLeg?.instruction;
    if (closing && isBuy(closing) === buy) return closing;
    return buy ? "buyToOpen" : "sellToOpen";
  }

  private fitted(pick: Pick): Pick {
    if (!this.trade.positionId) return pick;
    return { ...pick, instruction: this.instructionFor(pick.contract.symbol, isBuy(pick.instruction)) };
  }

  /** `legs` with one more, which joins a leg of the same contract and side. */
  private withLeg(legs: Leg[], { contract, instruction, quantity }: Pick): Leg[] {
    const { symbol } = contract;
    const existing = legs.findIndex(
      (leg) => leg.order.symbol === symbol && leg.order.instruction === instruction,
    );
    if (existing < 0) {
      return [...legs, { id: this.nextLegId++, contract, order: { symbol, quantity, instruction } }];
    }
    return legs.map((leg, index) => {
      if (index !== existing) return leg;
      // The contract just chosen is this one, not the one the leg was to become.
      this.moves.delete(leg.id);
      const held = leg.excluded ? 0 : leg.order.quantity;
      return { ...leg, excluded: false, order: { ...leg.order, quantity: held + quantity } };
    });
  }

  /** Why these cannot join the legs already there, or null. */
  addRefusal(added: Pick[]): string | null {
    const picks = added.map((pick) => this.fitted(pick));
    const opposed = picks.find(({ contract, instruction }) =>
      this.includedLegs.some(
        ({ order }) => order.symbol === contract.symbol && order.instruction !== instruction,
      ),
    );
    if (opposed) {
      return `${legTitle(opposed.contract)} is already here on the other side. One order cannot buy and sell it.`;
    }
    const more = picks.filter(
      ({ contract, instruction }) =>
        !this.legs.some(
          ({ order }) => order.symbol === contract.symbol && order.instruction === instruction,
        ),
    );
    const total = this.legs.length + more.length;
    return total > MAX_LEGS
      ? `That would make ${total} legs. An order holds up to ${MAX_LEGS}, so remove ${total - MAX_LEGS} first.`
      : null;
  }

  /** Adds a strategy's legs, or puts them in place of the current ones. */
  addStrategy(picks: Pick[], replace: boolean): boolean {
    if (this.builderLocked || !this.health || picks.length === 0) return false;
    if (!replace && this.addRefusal(picks)) return false;
    if (replace) {
      // The scenario and ticket inputs were for the earlier legs.
      this.scenario = { date: null, range: null, iv: null };
      this.quantityText = "1";
      this.orderExecution = "limit";
      this.clearShown();
    }
    this.legs = picks.reduce(
      (legs, pick) => this.withLeg(legs, this.fitted(pick)),
      replace ? [] : this.legs,
    );
    this.selectedLeg = null;
    this.view = "builder";
    this.legsChanged("The legs changed.");
    const [front] = picks.map((pick) => pick.contract.expiration.key).sort(compareKeys);
    if (front) this.selectExpiry(front);
    void this.pollQuotes();
    void this.pollLegChains();
    return true;
  }

  addLeg(contract: OptionContract, instruction: Instruction): void {
    if (this.builderLocked || !this.health) return;
    const pick = this.fitted({ contract, instruction, quantity: 1 });
    const refusal = this.addRefusal([pick]);
    if (refusal) {
      this.notice = { text: refusal, tone: "warn" };
      this.changed();
      return;
    }
    this.legs = this.withLeg(this.legs, pick);
    this.selectedLeg = null;
    this.legsChanged("The legs changed.");
    void this.pollQuotes();
    void this.pollLegChains();
  }

  private editLeg(index: number, order: Partial<OrderLeg>, reason: string): void {
    if (this.builderLocked || !this.legs[index]) return;
    this.legs = this.legs.map((leg, at) =>
      at === index ? { ...leg, shares: {}, order: { ...leg.order, ...order } } : leg,
    );
    this.legsChanged(reason);
  }

  /** Whether another leg already trades `symbol` with `instruction`. */
  private duplicate(index: number, symbol: string, instruction: Instruction): boolean {
    const taken = this.legs.some(
      (leg, at) =>
        at !== index && leg.order.symbol === symbol && leg.order.instruction === instruction,
    );
    if (taken) {
      this.notice = { text: DUPLICATE, tone: "warn" };
      this.changed();
    }
    return taken;
  }

  private changeContract(index: number, contract: OptionContract, reason: string): boolean {
    const leg = this.legs[index];
    if (!leg) return false;
    const { instruction } = this.fitted({ contract, ...leg.order });
    if (this.duplicate(index, contract.symbol, instruction)) return false;
    this.legs = this.legs.map((each, at) =>
      at === index
        ? { ...each, contract, shares: {}, order: { ...each.order, symbol: contract.symbol, instruction } }
        : each,
    );
    this.legsChanged(reason);
    return true;
  }

  flipSide(index: number): void {
    const leg = this.legs[index];
    if (this.builderLocked || !leg) return;
    const { instruction } = this.fitted({
      contract: leg.contract,
      quantity: leg.order.quantity,
      instruction: flipped[leg.order.instruction],
    });
    if (!this.duplicate(index, leg.order.symbol, instruction)) {
      this.editLeg(index, { instruction }, "The leg side changed.");
    }
  }

  flipLegAction(index: number): void {
    const leg = this.legs[index];
    if (!leg || this.builderLocked) return;
    const action: Record<Instruction, Instruction> = {
      buyToOpen: "buyToClose", sellToOpen: "sellToClose",
      buyToClose: "buyToOpen", sellToClose: "sellToOpen",
    };
    const instruction = action[leg.order.instruction];
    if (!this.duplicate(index, leg.order.symbol, instruction)) {
      this.editLeg(index, { instruction }, "The leg instruction changed.");
    }
  }

  setLegQuantity(index: number, quantity: number): void {
    const leg = this.legs[index];
    if (!leg || !Number.isSafeInteger(quantity) || quantity < 1) return;
    if (quantity !== leg.order.quantity) {
      this.editLeg(index, { quantity }, "The leg quantity changed.");
    }
  }

  toggleExcluded(index: number): void {
    if (this.builderLocked || !this.legs[index]) return;
    this.legs = this.legs.map((leg, at) =>
      at === index ? { ...leg, excluded: !leg.excluded } : leg,
    );
    this.legsChanged(this.legs[index]!.excluded ? "A leg was excluded." : "A leg was included.");
  }

  /** The other right at the same strike and expiry, where listed. */
  otherRight(index: number): OptionContract | undefined {
    const leg = this.legs[index];
    if (!leg) return undefined;
    const row = this.chainFor(leg.contract.expiration.key).find(
      (each) => each.strike === leg.contract.strike,
    );
    return row?.[leg.contract.right === "call" ? "put" : "call"]?.contract;
  }

  switchRight(index: number): void {
    const target = this.otherRight(index);
    if (this.builderLocked || !target) return;
    if (this.changeContract(index, target, "The leg type changed.")) void this.pollQuotes();
  }

  /** Moves a leg to another listed strike of its own expiry. */
  moveStrike(index: number, contract: OptionContract): void {
    const leg = this.legs[index];
    if (
      this.builderLocked ||
      !leg ||
      leg.order.symbol === contract.symbol ||
      !sameKey(contract.expiration.key, leg.contract.expiration.key)
    ) {
      return;
    }
    if (this.changeContract(index, contract, "The strike changed.")) void this.pollQuotes();
  }

  selectLeg(index: number | null): void {
    if (this.builderLocked) return;
    this.selectedLeg = index;
    this.changed();
  }

  removeLeg(index: number): void {
    if (this.builderLocked || !this.legs[index]) return;
    this.legs = this.legs.filter((_, at) => at !== index);
    this.selectedLeg = null;
    if (this.legs.length === 0) this.resetTicketTrade();
    this.legsChanged("The legs changed.");
  }

  clearLegs(): void {
    if (this.builderLocked) return;
    this.legs = [];
    this.selectedLeg = null;
    this.resetTicketTrade();
    this.legsChanged("The legs were cleared.");
  }

  /** A fresh ticket for a position keeps its routing and infers a new order role. */
  private resetTicketTrade(): void {
    this.trade = this.trade.positionId ? { ...this.trade, role: null } : newTrade();
  }

  // Closing and rolling

  /** Adds legs that close what is held of an order to the new one. */
  addClosing(orderId: string, legs: OrderLeg[]): void {
    this.addOnce(orderId, legs.flatMap(({ symbol, quantity, instruction }) => {
      const contract = this.holdings.find((held) => held.symbol === symbol)?.contract;
      return contract ? [{ contract, quantity, instruction }] : [];
    }));
  }

  /**
   * Adds what an order's legs still lack in the new order, so that asking twice
   * adds nothing and no leg closes more than is held. The counts are contracts,
   * so the new order becomes one unit of them.
   */
  private addOnce(orderId: string, picks: Pick[]): boolean {
    if (this.builderLocked || !this.health) return false;
    const wanted = picks.map((pick) => this.fitted(pick));
    const refusal = this.addRefusal(wanted);
    if (refusal) {
      this.notice = { text: refusal, tone: "warn" };
      this.changed();
      return false;
    }
    const joins = (leg: Leg, { contract, instruction }: Pick) =>
      !leg.excluded && leg.order.symbol === contract.symbol && leg.order.instruction === instruction;
    const units = (this.legs.length > 0 && parseQuantity(this.quantityText)) || 1;
    const added = wanted.flatMap((pick): Pick[] => {
      const leg = this.legs.find((each) => joins(each, pick));
      const closing = this.holdings.find((held) => held.symbol === pick.contract.symbol)?.closingLeg;
      const room = closing?.instruction === pick.instruction
        ? closing.quantity - (leg?.order.quantity ?? 0) * units
        : Infinity;
      const quantity = Math.min(pick.quantity - (leg?.shares?.[orderId] ?? 0), room);
      return quantity > 0 ? [{ ...pick, quantity }] : [];
    });
    if (added.length === 0) return true;
    this.legs = this.legs.map((leg) => ({
      ...leg, order: { ...leg.order, quantity: leg.order.quantity * units },
    }));
    this.quantityText = "1";
    this.addStrategy(added, false);
    this.legs = this.legs.map((leg) => {
      const pick = wanted.find((each) => joins(leg, each));
      return pick ? { ...leg, shares: { ...leg.shares, [orderId]: pick.quantity } } : leg;
    });
    return true;
  }

  /** The active expiration's date when it is later than those legs'. Otherwise the host picks one. */
  rollDate(legs: OrderLeg[]): string | null {
    const dates = legs.flatMap(({ symbol }) =>
      this.holdings.find((held) => held.symbol === symbol)?.contract?.expiration.key.date ?? []);
    const active = this.activeExpiry?.date;
    return active && dates.length > 0 && dates.every((date) => date < active) ? active : null;
  }

  /** Adds the host's legs that close what is held of an order and open it at a later expiration. */
  async roll(orderId: string, date: string | null): Promise<void> {
    const { positionId } = this.trade;
    if (!positionId || this.rolling || this.builderLocked) return;
    this.rolling = true;
    this.changed();
    const request: RollPositionRequest = { positionId, orderId, date };
    try {
      const { expiration, legs } = await this.api.post<RollPositionResponse>(routes.ROLL_POSITION, request);
      if (this.trade.positionId !== positionId) return;
      const picks = legs.map(({ contract, order }) => ({
        contract, quantity: order.quantity, instruction: order.instruction,
      }));
      if (this.addOnce(orderId, picks)) this.selectExpiry(expiration.key);
    } catch (error) {
      if (this.trade.positionId === positionId) this.notice = { text: message(error), tone: "warn" };
    } finally {
      this.rolling = false;
      this.changed();
    }
  }

  // Analysis

  /** Analyzes legs that are not in the builder; returns why it could not as text. */
  async estimate(picks: Pick[]): Promise<AnalyzeResponse | string> {
    const request: AnalyzeRequest = {
      symbol: this.symbol,
      legs: picks.map(({ contract, instruction, quantity }) => ({
        symbol: contract.symbol,
        quantity,
        instruction,
      })),
      quantity: 1,
      limit: null,
      valuationAt: null,
      ivMultiplier: null,
      range: null,
    };
    try {
      return await this.api.post<AnalyzeResponse>(routes.ANALYZE, request);
    } catch (error) {
      return message(error);
    }
  }

  setScenario(change: Partial<Scenario>): void {
    this.scenario = { ...this.scenario, ...change };
    this.invalidateAnalysis();
    this.changed();
  }

  resetScenario(): void {
    this.setScenario({ date: null, range: null, iv: null });
  }

  private invalidateAnalysis(): void {
    this.invalidateValuation();
    this.analysisGeneration += 1;
    this.analysis = null;
    this.analysisError = null;
    const idle = this.includedLegs.length === 0;
    if (idle) this.clearShown();
    this.analysisDue = idle
      ? null
      : (this.analysisDue ?? this.clock.monotonic() + ANALYSIS_DEBOUNCE_MS);
  }

  private clearShown(): void {
    this.kept = null;
    this.displayEpoch += 1;
  }

  /** Runs the analysis again without making the current one outdated. */
  private refreshAnalysis(): void {
    if (this.trade.positionId) {
      this.valuationDue ??= this.clock.monotonic() + ANALYSIS_DEBOUNCE_MS;
    }
    if (this.includedLegs.length > 0) {
      this.analysisDue ??= this.clock.monotonic() + ANALYSIS_DEBOUNCE_MS;
    }
  }

  /** The builder's table, when it shows. */
  private get wantedTable(): TableSize | null {
    return this.view === "builder" && this.payoffMode === "table" ? this.tableSize : null;
  }

  // The position with its draft

  /** Shows one of the payoffs the host offers. */
  setPositionView(view: PositionView): void {
    this.wantedView = view;
    this.viewDrafting = this.includedLegs.length > 0;
    this.invalidateValuation();
    this.changed();
  }

  private invalidateValuation(): void {
    this.valuationGeneration += 1;
    this.valuationCurrent = false;
    this.valuationDue = this.trade.positionId
      ? (this.valuationDue ?? this.clock.monotonic() + ANALYSIS_DEBOUNCE_MS)
      : null;
  }

  /** The legs that would join the position. */
  private get valuationDraft(): AnalyzePositionRequest["draft"] {
    const quantity = parseQuantity(this.quantityText);
    if (this.includedLegs.length === 0 || quantity === null) return null;
    return {
      legs: this.includedLegs.map((leg) => leg.order),
      quantity,
      limit: this.limitEdited && this.orderExecution === "limit" ? this.orderLimit : null,
    };
  }

  private async pollValuation(): Promise<void> {
    const { positionId } = this.trade;
    if (!this.health || this.valuationBusy || !positionId) return;
    this.valuationDue = null;
    const generation = this.valuationGeneration;
    const { date, range, iv } = this.scenario;
    const request: AnalyzePositionRequest = {
      positionId,
      // The first and the last leg of an order change which payoffs there are.
      view: this.viewDrafting === this.includedLegs.length > 0 ? this.wantedView : null,
      draft: this.valuationDraft,
      ivMultiplier: iv,
      datePercent: date ?? 0,
      rangePercent: range,
      table: this.wantedTable,
    };
    this.valuationBusy = true;
    let data: AnalyzePositionResponse | null = null;
    let failure: string | null = null;
    try {
      data = await this.api.post<AnalyzePositionResponse>(routes.ANALYZE_POSITION, request);
    } catch (error) {
      failure = message(error);
    }
    this.valuationBusy = false;
    if (this.trade.positionId !== positionId) return;
    const current = generation === this.valuationGeneration;
    // An outdated answer still keeps the chart moving during a drag.
    if (data || current) this.valuation = data;
    if (current) {
      this.valuationError = failure;
      this.valuationCurrent = data !== null;
    }
    this.changed();
  }

  /** Follows the builder's position, whose orders fill and expire. */
  private async pollPosition(): Promise<void> {
    const { positionId } = this.trade;
    if (!this.health || this.positionBusy || !positionId) return;
    this.positionBusy = true;
    try {
      const positions = await this.api.get<TrackedPosition[]>(routes.TRACKED_POSITIONS);
      const position = positions.find((each) => each.positionId === positionId);
      if (this.trade.positionId === positionId && position) this.applyPosition(position);
    } catch (error) {
      if (this.trade.positionId === positionId) this.positionError = message(error);
    }
    this.positionBusy = false;
    this.changed();
  }

  private applyPosition(position: TrackedPosition): void {
    const before = JSON.stringify(this.position?.contracts);
    this.position = position;
    this.positionError = null;
    if (this.trade.strategyId !== position.strategyId) {
      this.trade = { ...this.trade, strategyId: position.strategyId };
      this.invalidateReview("The position's strategy changed.");
    }
    if (JSON.stringify(position.contracts) !== before) this.invalidateValuation();
  }

  private async pollAnalysis(): Promise<void> {
    const legs = this.includedLegs;
    if (!this.health || this.analysisBusy || legs.length === 0) return;
    this.analysisDue = null;
    const quantity = parseQuantity(this.quantityText);
    if (quantity === null) {
      // Nothing is on its way, so the last figures are not merely pending.
      this.clearShown();
      this.changed();
      return;
    }
    const generation = this.analysisGeneration;
    const epoch = this.displayEpoch;
    const { date, range, iv } = this.scenario;
    const table = this.trade.positionId ? null : this.wantedTable;
    const request: AnalyzeRequest = {
      symbol: this.symbol,
      legs: legs.map((leg) => leg.order),
      quantity,
      limit: this.limitEdited && this.orderExecution === "limit" ? this.orderLimit : null,
      valuationAt: null,
      ivMultiplier: iv,
      range: null,
      datePercent: date ?? 0,
      rangePercent: range,
      ...(table && { table }),
    };
    this.analysisBusy = true;
    let data: AnalyzeResponse | null = null;
    let failure: string | null = null;
    try {
      data = await this.api.post<AnalyzeResponse>(routes.ANALYZE, request);
    } catch (error) {
      failure = message(error);
    }
    this.analysisBusy = false;
    if (this.analysisGeneration !== generation) {
      // Too old to inform the ticket, but it keeps the chart moving during a drag.
      if (data && epoch === this.displayEpoch) {
        this.kept = data;
        this.changed();
      }
      return;
    }
    this.analysis = data;
    this.kept = data;
    this.analysisError = failure;
    if (this.ticket.kind === "editing") {
      this.packageMarket = data?.market ?? null;
      if (data) this.limitPricing = data.limitPricing ?? null;
      this.followMidpoint();
      // Analysis may establish or change the automatic direction of a typed limit.
      if (data && this.orderExecution === "limit" && this.limitEdited && JSON.stringify(request.limit) !== JSON.stringify(this.orderLimit)) {
        this.invalidateAnalysis();
      }
    }
    this.checkReview();
    this.changed();
  }

  // Ticket

  private followMidpoint(): void {
    if (!this.limitEdited) {
      const market = this.packageMarket;
      this.limitText = market && !market.stale ? this.formatLimit(market.mid.price) : "";
    }
  }

  get limitUnit(): LimitUnit {
    return this.limitPricing?.cashMultiplier ? this.preferredLimitUnit : "points";
  }

  private get limitFactor(): number {
    return this.limitUnit === "cash" ? (this.limitPricing?.cashMultiplier ?? 1) : 1;
  }

  formatLimit(points: number): string {
    return limitPrice(points * this.limitFactor);
  }

  private get enteredLimitPrice(): number | null {
    const value = parsePrice(this.limitText);
    if (value === null || value % this.limitFactor !== 0) return null;
    return value / this.limitFactor;
  }

  get priceEffect(): PriceEffect | null {
    if (this.manualEffect !== null) return this.manualEffect;
    const market = this.packageMarket?.mid.effect ?? this.limitPricing?.directionWithoutQuotes ?? null;
    const effects = this.limitPricing?.effects ?? [];
    if (effects.length === 1) return effects[0] ?? null;
    if (!this.limitEdited) return market;
    if (this.enteredLimitPrice === 0 && effects.includes("even")) return "even";
    return market === "even" ? null : market;
  }

  get orderLimit(): OrderLimit | null {
    if (!this.limitEdited) return this.packageMarket?.stale ? null : (this.packageMarket?.mid ?? null);
    const price = this.enteredLimitPrice;
    const effect = this.priceEffect;
    if (effect === null || price === null || (effect === "even") !== (price === 0)) return null;
    if (!this.limitPricing?.effects.includes(effect)) return null;
    return { effect, price };
  }

  private get orderTicket(): OrderTicket | null {
    const quantity = parseQuantity(this.quantityText);
    const market = this.orderExecution === "market";
    const limit = market ? null : this.orderLimit;
    if (quantity === null || (!market && limit === null)) return null;
    return {
      symbol: this.symbol,
      legs: this.includedLegs.map((leg) => leg.order),
      quantity,
      limit,
      ...(market && { execution: "market" as const }),
      timeInForce: this.timeInForce,
    };
  }

  get reviewReason(): string | null {
    if (!this.health) return "Reconnect to the local host.";
    if (this.legs.length === 0) return "Add at least one leg.";
    if (this.includedLegs.length === 0) return "Include at least one leg.";
    if (!this.quotesSuffice) {
      if (!this.quotesOld) return "Wait for current quotes.";
      return this.orderExecution === "market"
        ? "A market order needs current quotes. Use a limit while the market is closed."
        : this.feed === "stale"
          ? `Quotes are from ${time(this.underlying?.quoteAt)}. Set a limit, such as Mid, to review the order.`
          : "A leg's quote is old. Set a limit, such as Mid, to review the order.";
    }
    if (this.moving) return "Wait for the leg expiration to load.";
    if (parseQuantity(this.quantityText) === null) return "Enter a positive quantity.";
    if (this.orderExecution === "market" && !this.packageMarket) return "Wait for bid and ask prices on every leg.";
    if (this.orderExecution === "limit" && this.limitEdited && this.priceEffect === null) return "Choose a price direction or wait for the spread midpoint.";
    if (!this.orderTicket) return "Enter a valid limit for the selected direction and unit.";
    if (this.trade.mode === "paper" && !this.trade.positionId && !this.trade.strategyId) {
      return "Select a strategy for the new paper position.";
    }
    return null;
  }

  setQuantity(text: string): void {
    this.quantityText = text;
    this.ticketChanged("The order inputs changed.");
  }

  /** The mode and strategy of an order with a position are the position's. */
  setTrade(change: Partial<Omit<TradeIntent, "positionId">>): void {
    if (this.builderLocked) return;
    const { mode, role, strategyId } = { ...this.trade, ...change };
    this.trade = this.trade.positionId
      ? { ...this.trade, role }
      : { mode, role, strategyId, positionId: null };
    this.invalidateReview("The trade assignment changed.");
    this.changed();
  }

  // Drafts

  /** An order is on its way or its outcome is unknown, so the ticket must stay in view. */
  get draftHeld(): boolean {
    return (
      this.builderLocked ||
      this.ticket.kind === "unknown" ||
      (this.ticket.kind === "result" && isUncertain(this.ticket.order))
    );
  }

  /** Whether that position's ticket has legs that were not sent. */
  hasDraft(positionId: string): boolean {
    const draft = this.trade.positionId === positionId ? this : this.drafts.get(positionId);
    return (draft?.legs.length ?? 0) > 0;
  }

  /**
   * Turns the builder to a position, or to an order without one. The draft it
   * leaves is kept, and the one last left there comes back.
   */
  openDraft(position: TrackedPosition | null): boolean {
    const positionId = position?.positionId ?? null;
    if (this.trade.positionId === positionId) {
      if (position) this.applyPosition(position);
      return true;
    }
    if (this.draftHeld) return false;
    this.setAside();
    // A question about the other draft must not be answered for this one.
    this.confirmation = null;
    const draft = this.drafts.get(positionId);
    this.drafts.delete(positionId);
    const symbol = draft?.symbol ?? position?.symbol ?? this.symbol;
    if (symbolName(symbol) !== symbolName(this.symbol)) this.setMarket(symbol);
    this.enteredSymbol = draft?.enteredSymbol ?? symbol;
    this.symbolInput = symbolName(symbol);
    const nearest = (position?.contracts ?? [])
      .flatMap((held) => (held.contract && !held.expired ? [held.contract.expiration.key] : []))
      .sort(compareKeys)[0];
    // A date can have passed while the draft was aside.
    const listed = (key: ExpirationKey) =>
      this.expirations === null || this.expirations.some((item) => sameKey(item.key, key));
    const expiry = [draft?.activeExpiry, nearest].find((key) => key && listed(key));
    if (expiry && !sameKey(expiry, this.activeExpiry)) {
      this.activeExpiry = expiry;
      this.resetChain();
      this.forgetChainQuotes(expiry);
    }
    this.trade = position
      ? {
          mode: position.mode,
          role: draft?.trade.role ?? null,
          positionId,
          strategyId: position.strategyId,
        }
      : (draft?.trade ?? newTrade());
    this.legs = draft?.legs ?? [];
    this.scenario = draft?.scenario ?? { date: null, range: null, iv: null };
    this.quantityText = draft?.quantityText ?? "1";
    this.limitText = draft?.limitText ?? "";
    this.preferredLimitUnit = draft?.limitUnit ?? this.preferredLimitUnit;
    this.limitEdited = draft?.limitEdited ?? false;
    this.manualEffect = draft?.manualEffect ?? null;
    this.timeInForce = draft?.timeInForce ?? "day";
    this.orderExecution = draft?.orderExecution ?? "limit";
    this.showPosition(position);
    return true;
  }

  /** Keeps the draft in view for its return. A finished order's result goes. */
  private setAside(): void {
    this.invalidateReview("The position changed.");
    if (this.ticket.kind === "result") {
      const { order } = this.ticket;
      this.startNewTicket();
      // Legs that were sent are not a draft. In a position they are gone already.
      if (!isRefused(order) && !this.trade.positionId) return;
    }
    this.drafts.set(this.trade.positionId, {
      trade: this.trade,
      symbol: this.symbol,
      enteredSymbol: this.enteredSymbol,
      activeExpiry: this.activeExpiry,
      legs: this.legs,
      scenario: this.scenario,
      quantityText: this.quantityText,
      limitText: this.limitText,
      limitUnit: this.preferredLimitUnit,
      limitEdited: this.limitEdited,
      manualEffect: this.manualEffect,
      timeInForce: this.timeInForce,
      orderExecution: this.orderExecution,
    });
  }

  /** What was shown described another position. */
  private showPosition(position: TrackedPosition | null): void {
    this.position = position;
    this.positionError = null;
    this.wantedView = null;
    this.valuation = null;
    this.valuationError = null;
    this.selectedLeg = null;
    this.moves.clear();
    this.ticketNote = null;
    this.packageMarket = null;
    this.limitPricing = null;
    this.view = "builder";
    this.clearShown();
    this.followMidpoint();
    this.invalidateAnalysis();
    this.changed();
    void this.pollMarket();
    void this.pollQuotes();
    void this.pollLegChains();
  }

  /** Makes the order being drafted without a position the next order of one. */
  moveDraftTo(position: TrackedPosition): boolean {
    if (this.trade.positionId || this.draftHeld) return false;
    if (position.mode !== this.trade.mode || position.symbol !== this.symbol) return false;
    this.invalidateReview("The position changed.");
    this.drafts.delete(position.positionId);
    this.trade = {
      mode: position.mode,
      role: null,
      positionId: position.positionId,
      strategyId: position.strategyId,
    };
    this.showPosition(position);
    this.legs = this.legs.map((leg) => ({
      ...leg,
      order: { ...leg.order, ...this.instructionOf(leg) },
    }));
    return true;
  }

  private instructionOf(leg: Leg): { instruction: Instruction } {
    return { instruction: this.instructionFor(leg.order.symbol, isBuy(leg.order.instruction)) };
  }

  /** Opens a position's ticket, with `picks` in place of its draft when there are any. */
  startPositionOrder(position: TrackedPosition, picks: Pick[]): boolean {
    if (!this.canStartPositionOrder || !this.openDraft(position)) return false;
    if (picks.length > 0) {
      // The host tells a close from an adjustment by its legs.
      this.trade = { ...this.trade, role: null };
      this.addStrategy(picks, true);
    }
    return true;
  }

  get canStartPositionOrder(): boolean {
    return this.health !== null && !this.draftHeld;
  }

  setLimit(text: string): void {
    this.limitEdited = true;
    this.limitText = text;
    this.ticketChanged("The limit changed.");
  }

  applyPreset(limit: OrderLimit): void {
    this.limitEdited = true;
    this.manualEffect = limit.effect;
    this.limitText = this.formatLimit(limit.price);
    this.ticketChanged("The limit changed.");
  }

  setPriceEffect(effect: PriceEffect | null): void {
    this.manualEffect = effect;
    if (effect !== null) this.limitEdited = true;
    if (effect === "even") this.limitText = this.formatLimit(0);
    this.ticketChanged("The price effect changed.");
  }

  setLimitUnit(unit: LimitUnit): void {
    if (unit === this.limitUnit) return;
    const amount = this.enteredLimitPrice;
    if (this.limitText.trim() !== "" && amount === null) {
      this.ticketNote = "Enter a valid amount before changing units.";
      this.changed();
      return;
    }
    const displayed = amount === null ? 0 : amount * (unit === "cash" ? (this.limitPricing?.cashMultiplier ?? 1) : 1);
    if (!Number.isSafeInteger(displayed)) {
      this.ticketNote = "This limit is too large to display in that unit.";
      this.changed();
      return;
    }
    this.preferredLimitUnit = unit;
    this.limitText = amount === null ? "" : limitPrice(displayed);
    this.ticketNote = null;
    this.changed();
  }

  setTimeInForce(value: TimeInForce): void {
    if (this.timeInForce === value || (value === "gtc" && this.orderExecution === "market")) return;
    this.timeInForce = value;
    this.ticketChanged("Time in force changed.");
  }

  setOrderExecution(execution: OrderExecution): void {
    if (this.orderExecution === execution) return;
    this.orderExecution = execution;
    if (execution === "market") this.timeInForce = "day";
    this.ticketChanged("The order type changed.");
  }

  private ticketChanged(reason: string): void {
    this.invalidateReview(reason);
    this.invalidateAnalysis();
    this.changed();
  }

  private legsChanged(reason: string): void {
    if (this.legs.length === 0) this.orderExecution = "limit";
    this.packageMarket = null;
    this.limitPricing = null;
    this.limitEdited = false;
    this.manualEffect = null;
    this.followMidpoint();
    this.ticketChanged(reason);
  }

  invalidateReview(reason: string): void {
    if (this.ticket.kind === "review" || this.ticket.kind === "previewing") {
      this.ticketGeneration += 1;
      this.ticket = { kind: "editing" };
      this.ticketNote = reason;
      this.changed();
    }
  }

  private checkReview(): void {
    if (this.ticket.kind !== "review") return;
    const { preview, requested, received } = this.ticket;
    const window = preview.reviewExpiresAt - preview.createdAt;
    let reason: string;
    if (this.moving) {
      reason = "The leg expiration changed.";
    } else if (!this.quotesSuffice) {
      reason = "Quotes are unavailable. Review the order again when they return.";
    } else if (
      this.clock.monotonic() - received >= window ||
      this.clock.wall() >= preview.reviewExpiresAt
    ) {
      reason = "The review expired. Review the order again.";
    } else if (JSON.stringify({ ticket: this.orderTicket, trade: this.trade }) !== requested) {
      reason = "The order inputs changed.";
    } else {
      return;
    }
    this.invalidateReview(reason);
  }

  async review(): Promise<void> {
    if (this.ticket.kind !== "editing" || this.reviewReason !== null) return;
    const ticket = this.orderTicket;
    if (!ticket) return;
    const input = { ticket, trade: this.trade };
    const generation = this.ticketGeneration;
    this.ticket = { kind: "previewing" };
    this.ticketNote = null;
    this.changed();
    const stale = () => generation !== this.ticketGeneration || this.ticket.kind !== "previewing";
    try {
      const preview = await this.api.post<OrderPreviewResponse>(routes.ORDER_PREVIEW, input);
      if (stale()) return;
      this.ticket = {
        kind: "review",
        preview,
        requested: JSON.stringify(input),
        received: this.clock.monotonic(),
        idempotencyKey: crypto.randomUUID(),
      };
      this.checkReview();
    } catch (error) {
      if (stale()) return;
      this.ticket = { kind: "editing" };
      this.ticketNote = message(error);
    }
    this.changed();
  }

  /** Sends the reviewed preview once. Nothing here ever sends it again. */
  async submit(): Promise<void> {
    this.checkReview();
    if (this.ticket.kind !== "review") return;
    const { preview, idempotencyKey } = this.ticket;
    this.storage.setItem(SENDING_PREFIX + idempotencyKey, preview.previewId);
    this.ticket = { kind: "sending" };
    this.changed();
    try {
      const data = await this.api.post<SubmitOrderResponse>(routes.ORDER_SUBMIT, {
        previewId: preview.previewId,
        idempotencyKey,
      });
      this.showResult(data.order, idempotencyKey, data.positionId ?? data.order.positionId);
    } catch (error) {
      if (error instanceof HostError && error.rejected) {
        this.storage.removeItem(SENDING_PREFIX + idempotencyKey);
        this.ticket = { kind: "editing" };
        this.ticketNote = error.message;
      } else {
        this.ticket = { kind: "unknown" };
      }
    }
    this.changed();
    void this.pollResult();
    void this.pollPosition();
  }

  private showResult(order: OrderSummary, idempotencyKey: string, positionId: string | null): void {
    const settled = this.ticket.kind === "result" && !isUncertain(this.ticket.order);
    this.ticket = { kind: "result", order, idempotencyKey, positionId };
    if (isUncertain(order)) return;
    this.storage.removeItem(SENDING_PREFIX + idempotencyKey);
    if (this.trade.positionId && !settled && !isRefused(order)) {
      // The order is now one of the position's own, so its legs are no longer new.
      this.legs = [];
      this.selectedLeg = null;
      this.quantityText = "1";
      this.legsChanged("The order was sent.");
    }
  }

  private pendingSends(): string[] {
    return Array.from({ length: this.storage.length }, (_, index) => this.storage.key(index)).filter(
      (key): key is string => key !== null && key.startsWith(SENDING_PREFIX),
    );
  }

  editAfterResult(): void {
    if (this.ticket.kind !== "result" || isUncertain(this.ticket.order)) return;
    const { order } = this.ticket;
    if (isOpen(order)) this.confirmation = { kind: "leaveOrder", orderId: order.orderId };
    else this.startNewTicket();
    this.changed();
  }

  private startNewTicket(): void {
    this.resetTicketTrade();
    if (this.trade.positionId) this.timeInForce = "day";
    this.ticket = { kind: "editing" };
    this.ticketNote = null;
    if (this.orderExecution === "market") {
      this.orderExecution = "limit";
      this.limitEdited = false;
      this.manualEffect = null;
      this.followMidpoint();
    }
  }

  // Sent order

  canCancel(order: OrderSummary): boolean {
    return this.health !== null && !this.canceling && order.cancelable;
  }

  /** Uses the latest Builder result when present. The host rechecks cancelability. */
  private async cancel({ orderId, order: displayed, refresh }: Extract<Confirmation, { kind: "cancel" }>): Promise<void> {
    const order = this.ticket.kind === "result" && this.ticket.order.orderId === orderId
      ? this.ticket.order : displayed;
    if (order?.orderId !== orderId || !this.canCancel(order)) return;
    this.canceling = true;
    this.changed();
    try {
      const data = await this.api.post<CancelOrderResponse>(routes.CANCEL_ORDER, { orderId });
      this.notice = {
        text: `Cancel ${title(data.cancellationState)} · ${data.order.orderId}`,
        tone: CANCEL_TONES[data.cancellationState],
      };
      this.updateResult([data.order]);
    } catch (error) {
      this.notice =
        error instanceof HostError && error.rejected
          ? { text: error.message, tone: "neg" }
          : { text: UNKNOWN_CANCEL, tone: "warn" };
    }
    this.canceling = false;
    this.changed();
    refresh?.();
    void this.pollResult();
  }

  // Confirmations

  ask(confirmation: Confirmation): void {
    this.confirmation = confirmation;
    this.changed();
  }

  dismissConfirmation(): void {
    if (this.confirmation?.kind === "symbol") this.symbolInput = symbolName(this.symbol);
    this.confirmation = null;
    this.changed();
  }

  /** `input` is the text of a prompt, ignored by plain confirmations. */
  confirm(input = ""): void {
    const confirmation = this.confirmation;
    if (!confirmation) return;
    const quantity = confirmation.kind === "legQuantity" ? parseQuantity(input) : null;
    if (confirmation.kind === "legQuantity" && quantity === null) return;
    this.confirmation = null;
    switch (confirmation.kind) {
      case "symbol":
        this.changeSymbol(confirmation.symbol);
        break;
      case "cancel":
        void this.cancel(confirmation);
        break;
      case "legQuantity":
        this.editLeg(confirmation.index, { quantity: quantity! }, "The leg quantity changed.");
        break;
      case "reconciled":
        for (const key of this.pendingSends()) this.storage.removeItem(key);
        this.startNewTicket();
        break;
      case "leaveOrder":
        if (this.ticket.kind === "result" && !isUncertain(this.ticket.order)) {
          this.startNewTicket();
        }
        break;
      case "pauseTracking":
        void this.jobs.setSchedule("orderTracking", { enabled: false });
        break;
      case "replaceTicket":
        confirmation.apply();
        break;
    }
    this.changed();
  }

  dismissNotice(): void {
    this.notice = null;
    this.changed();
  }
}

/** Still working, or not yet known to have been canceled. */
export const isOpen = (order: OrderSummary): boolean =>
  order.cancelable || order.status === "pendingCancel";

export const isRefused = (order: OrderSummary): boolean =>
  order.status === "rejected" || order.submissionState === "rejected";

export const isUncertain = (order: OrderSummary): boolean =>
  order.submissionState === "pending" || order.submissionState === "unknown";

function message(error: unknown): string {
  return error instanceof HostError ? error.message : "The local host did not respond.";
}
