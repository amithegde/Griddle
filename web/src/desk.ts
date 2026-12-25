// The workspace state and every rule about when an order may be reviewed,
// submitted or canceled. Views read it and call its actions.
import { HostError, type Api } from "./api";
import {
  routes,
  type AddAppRequest,
  type AnalyzeRequest,
  type AnalyzeResponse,
  type CancelOrderResponse,
  type Expiration,
  type ExpirationKey,
  type ExpirationsResponse,
  type FeedStatus,
  type HealthResponse,
  type Instruction,
  type OpenOrdersResponse,
  type OptionChainResponse,
  type OptionContract,
  type OrderHistoryResponse,
  type OrderLeg,
  type OrderLimit,
  type OrderPreviewResponse,
  type OrderSummary,
  type OrderTicket,
  type PackageMarket,
  type Position,
  type PositionsResponse,
  type PriceEffect,
  type Quote,
  type QuotesResponse,
  type SetTokenRequest,
  type SignInRequest,
  type SignInResponse,
  type StrategyGroup,
  type StrategyGroupsResponse,
  type SubmitOrderResponse,
  type TimeInForce,
  type TokenStatus,
} from "./api.gen";
import { limitPrice, marketDate, parsePrice, parseQuantity, title } from "./format";

const POLL_MS = 3_000;
const ANALYSIS_DEBOUNCE_MS = 100;
/** Marks a submission whose outcome this browser has not seen. */
const SENDING_PREFIX = "griddle.sending.";
const UNKNOWN_CANCEL = "Cancel status unknown. Check Open orders and Order history.";

export interface Leg {
  contract: OptionContract;
  order: OrderLeg;
}

export interface StrikeRow {
  strike: number;
  call?: OptionChainResponse["contracts"][number];
  put?: OptionChainResponse["contracts"][number];
}

export type Tab = "positions" | "groups" | "open" | "history";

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
  | { kind: "result"; order: OrderSummary; idempotencyKey: string }
  | { kind: "unknown" };

export type Confirmation =
  | { kind: "symbol"; symbol: string }
  | { kind: "cancel"; orderId: string }
  | { kind: "group"; positionIds: string[] }
  | { kind: "rename"; groupId: string }
  | { kind: "ungroup"; groupId: string }
  | { kind: "legQuantity"; index: number }
  | { kind: "reconciled" }
  | { kind: "load"; symbol: string; positions: Position[]; close: boolean };

export interface Scenario {
  date: number | null;
  range: number | null;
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
  chain: StrikeRow[] = [];
  /** Changes when the chain and ruler should start over. */
  marketView = 0;
  marketError: string | null = null;
  underlying: Quote | null = null;
  quotes: Quote[] = [];
  view: "chain" | "ruler" = "chain";

  legs: Leg[] = [];
  selectedLeg: number | null = null;
  /** The last sign-in started here. Its page's address is only held in memory. */
  private started: SignInResponse | null = null;
  private moveLeg: { index: number; contract: OptionContract } | null = null;

  analysis: AnalyzeResponse | null = null;
  analysisError: string | null = null;
  scenario: Scenario = { date: null, range: null, iv: null };
  packageMarket: PackageMarket | null = null;

  quantityText = "1";
  limitText = "";
  /** null while the limit follows the host midpoint. */
  manualEffect: PriceEffect | null = null;
  timeInForce: TimeInForce = "day";
  ticket: TicketState = { kind: "editing" };
  ticketNote: string | null = null;

  tab: Tab = "positions";
  panelCollapsed = false;
  positions: Position[] | null = null;
  groups: StrategyGroup[] | null = null;
  openOrders: OrderSummary[] | null = null;
  history: OrderSummary[] | null = null;
  tableError: string | null = null;
  sort: { column: number; ascending: boolean } | null = null;
  selectedPositions = new Set<string>();
  expanded = new Set<string>();

  confirmation: Confirmation | null = null;
  accountMutation = false;
  notice: string | null = null;

  private healthBusy = false;
  private marketBusy = false;
  private quoteBusy = false;
  private tableBusy = false;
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

  private version = 0;
  private listeners = new Set<() => void>();

  constructor(
    private readonly api: Api,
    private readonly storage: Storage,
    private readonly clock: Clock = systemClock,
  ) {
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
      void this.pollQuotes();
      void this.pollPortfolio();
      if (this.legs.length > 0 && !this.analysisBusy) {
        this.analysisDue ??= this.clock.monotonic();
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
      this.positions = this.groups = this.openOrders = this.history = null;
      this.selectedPositions.clear();
      this.expanded.clear();
      this.tableError = null;
      this.expirations = null;
      this.activeExpiry = null;
      this.resetMarket();
      // Closing legs were read from the earlier account's positions.
      if (this.legs.some((leg) => leg.order.instruction.endsWith("ToClose"))) {
        this.legs = [];
        this.selectedLeg = null;
      }
      this.legsChanged("The Schwab token changed.");
    }
    this.changed();
  }

  /** Sends a pasted token. Returns why it was refused, or null. */
  setToken(request: SetTokenRequest): Promise<string | null> {
    return this.changeToken(this.api.post<TokenStatus>(routes.TOKEN, request));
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
    this.resetChain();
  }

  /** Starts the chain and ruler over; spot and leg quotes still apply. */
  private resetChain(): void {
    this.chain = [];
    this.marketError = null;
    this.moveLeg = null;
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
          this.expirations = [...data.expirations].sort((a, b) => compareKeys(a.key, b.key));
          this.expirationsDate = date;
          const listed = this.expirations.some((item) => sameKey(item.key, this.activeExpiry));
          if (rolled && !listed) {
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
          this.applyChain(data);
        }
      }
    } catch (error) {
      if (generation === this.marketGeneration) this.marketError = message(error);
    } finally {
      this.marketBusy = false;
      this.changed();
    }
    if (again || generation !== this.marketGeneration) {
      await this.pollMarket();
      void this.pollQuotes();
    }
  }

  private applyChain(data: OptionChainResponse): void {
    const move = this.moveLeg;
    this.moveLeg = null;
    const leg = move && this.legs[move.index];
    if (move && leg && leg.contract === move.contract && this.ticket.kind !== "sending") {
      const target = data.contracts.find(
        ({ contract }) =>
          contract.strike === move.contract.strike && contract.right === move.contract.right,
      );
      if (target) {
        this.replaceContract(move.index, target.contract);
        this.legsChanged("The leg expiration changed.");
      } else {
        this.notice = "That strike is unavailable for the selected expiration.";
      }
    }
    const rows = new Map<number, StrikeRow>();
    for (const entry of data.contracts) {
      const { strike, right } = entry.contract;
      const row = rows.get(strike) ?? { strike };
      row[right] = entry;
      rows.set(strike, row);
    }
    this.chain = [...rows.values()].sort((a, b) => a.strike - b.strike);
    this.underlying ??= data.underlyingQuote;
  }

  private async pollQuotes(): Promise<void> {
    if (!this.health || this.quoteBusy) return;
    this.quoteBusy = true;
    const symbol = this.symbol;
    const generation = this.marketGeneration;
    const symbols = [symbol, ...this.legs.map((leg) => leg.order.symbol)].join(",");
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

  private async pollPortfolio(): Promise<void> {
    if (!this.health || this.tableBusy) return;
    this.tableBusy = true;
    const tab = this.tab;
    const generation = this.accountGeneration;
    const current = () => generation === this.accountGeneration;
    try {
      if (tab === "positions") {
        const data = await this.api.get<PositionsResponse>(routes.POSITIONS);
        if (current()) {
          this.positions = data.positions;
          const ids = new Set(data.positions.map((position) => position.positionId));
          this.selectedPositions = new Set([...this.selectedPositions].filter((id) => ids.has(id)));
        }
      } else if (tab === "groups") {
        const data = await this.api.get<StrategyGroupsResponse>(routes.STRATEGY_GROUPS);
        if (current()) this.groups = data.groups;
      } else if (tab === "open") {
        const data = await this.api.get<OpenOrdersResponse>(routes.OPEN_ORDERS);
        if (current()) {
          this.openOrders = data.orders;
          this.updateResult(data.orders);
        }
      } else {
        const data = await this.api.get<OrderHistoryResponse>(routes.ORDER_HISTORY, { limit: 100 });
        if (current()) {
          this.history = data.orders;
          this.updateResult(data.orders);
        }
      }
      if (this.tab === tab && current()) this.tableError = null;
    } catch (error) {
      if (this.tab === tab && current()) this.tableError = message(error);
    } finally {
      this.tableBusy = false;
      this.changed();
    }
    if (this.tab !== tab || !current()) await this.pollPortfolio();
  }

  get tableLoading(): boolean {
    return this.tableBusy;
  }

  get marketLoading(): boolean {
    return this.marketBusy;
  }

  private updateResult(orders: OrderSummary[]): void {
    if (this.ticket.kind !== "result") return;
    const { order, idempotencyKey } = this.ticket;
    const next = orders.find((candidate) => candidate.orderId === order.orderId);
    if (next) this.showResult(next, idempotencyKey);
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

  get builderLocked(): boolean {
    return this.ticket.kind === "sending";
  }

  quote(symbol: string): Quote | undefined {
    return this.quotes.find((quote) => quote.symbol === symbol);
  }

  /** The position of a leg expiry among the legs' expiries, nearest first. */
  expiryIndex(key: ExpirationKey): number | null {
    const keys = this.legs
      .map((leg) => leg.contract.expiration.key)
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
    if (this.builderLocked) return;
    const symbol = this.symbolInput.trim();
    if (!symbol) return;
    const same = (other: string) => other.toUpperCase() === symbol.toUpperCase();
    if (same(this.symbol) || same(this.enteredSymbol)) {
      void this.poll();
    } else if (this.legs.length === 0) {
      this.changeSymbol(symbol);
    } else {
      this.confirmation = { kind: "symbol", symbol };
      this.changed();
    }
  }

  private changeSymbol(symbol: string): void {
    this.enteredSymbol = this.symbol = this.symbolInput = symbol;
    this.expirations = null;
    this.activeExpiry = null;
    this.resetMarket();
    this.legs = [];
    this.selectedLeg = null;
    this.scenario = { date: null, range: null, iv: null };
    this.manualEffect = null;
    this.limitText = "";
    this.legsChanged("The symbol changed.");
    void this.pollMarket();
    void this.pollQuotes();
  }

  selectExpiry(key: ExpirationKey): void {
    if (this.builderLocked || sameKey(this.activeExpiry, key)) return;
    const index = this.selectedLeg;
    const leg = index === null ? undefined : this.legs[index];
    this.activeExpiry = key;
    this.resetChain();
    if (index !== null && leg && !sameKey(leg.contract.expiration.key, key)) {
      this.moveLeg = { index, contract: leg.contract };
    }
    this.checkReview();
    this.changed();
    void this.pollMarket();
  }

  stepExpiry(by: -1 | 1): void {
    const index =
      this.expirations?.findIndex((item) => sameKey(item.key, this.activeExpiry)) ?? -1;
    const next = index < 0 ? undefined : this.expirations?.[index + by];
    if (next) this.selectExpiry(next.key);
  }

  setView(view: "chain" | "ruler"): void {
    this.view = view;
    this.changed();
  }

  // Legs

  addLeg(contract: OptionContract, instruction: Instruction): void {
    if (this.builderLocked || !this.health) return;
    const existing = this.legs.findIndex(
      (leg) => leg.order.symbol === contract.symbol && leg.order.instruction === instruction,
    );
    if (existing >= 0) {
      this.legs = this.legs.map((leg, index) =>
        index === existing
          ? { ...leg, order: { ...leg.order, quantity: leg.order.quantity + 1 } }
          : leg,
      );
    } else if (this.legs.length < 4) {
      this.legs = [
        ...this.legs,
        { contract, order: { symbol: contract.symbol, quantity: 1, instruction } },
      ];
    } else {
      this.notice = "The ticket already has four legs.";
      this.changed();
      return;
    }
    this.selectedLeg = null;
    this.moveLeg = null;
    this.legsChanged("The legs changed.");
    void this.pollQuotes();
  }

  private editLeg(index: number, order: Partial<OrderLeg>, reason: string): void {
    if (this.builderLocked || !this.legs[index]) return;
    this.legs = this.legs.map((leg, at) =>
      at === index ? { ...leg, order: { ...leg.order, ...order } } : leg,
    );
    this.legsChanged(reason);
  }

  private replaceContract(index: number, contract: OptionContract): void {
    this.legs = this.legs.map((leg, at) =>
      at === index ? { contract, order: { ...leg.order, symbol: contract.symbol } } : leg,
    );
  }

  flipSide(index: number): void {
    const leg = this.legs[index];
    if (leg) {
      this.editLeg(index, { instruction: flipped[leg.order.instruction] }, "The leg side changed.");
    }
  }

  /** Moves a leg to another listed strike of its own expiry. */
  moveStrike(index: number, contract: OptionContract): void {
    const leg = this.legs[index];
    if (
      this.builderLocked ||
      !leg ||
      leg.order.symbol === contract.symbol ||
      !sameKey(this.activeExpiry, leg.contract.expiration.key) ||
      !sameKey(contract.expiration.key, leg.contract.expiration.key)
    ) {
      return;
    }
    this.replaceContract(index, contract);
    this.legsChanged("The strike changed.");
    void this.pollQuotes();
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
    this.moveLeg = null;
    this.legsChanged("The legs changed.");
  }

  clearLegs(): void {
    if (this.builderLocked) return;
    this.legs = [];
    this.selectedLeg = null;
    this.moveLeg = null;
    this.legsChanged("The legs were cleared.");
  }

  // Analysis

  setScenario(change: Partial<Scenario>): void {
    this.scenario = { ...this.scenario, ...change };
    this.invalidateAnalysis();
    this.changed();
  }

  resetScenario(): void {
    this.setScenario({ date: null, range: null, iv: null });
  }

  private invalidateAnalysis(): void {
    this.analysisGeneration += 1;
    this.analysis = null;
    this.analysisError = null;
    this.analysisDue =
      this.legs.length === 0
        ? null
        : (this.analysisDue ?? this.clock.monotonic() + ANALYSIS_DEBOUNCE_MS);
  }

  private async pollAnalysis(): Promise<void> {
    if (!this.health || this.analysisBusy || this.legs.length === 0) return;
    this.analysisDue = null;
    const quantity = parseQuantity(this.quantityText);
    if (quantity === null) return;
    const generation = this.analysisGeneration;
    const { date, range, iv } = this.scenario;
    const request: AnalyzeRequest = {
      symbol: this.symbol,
      legs: this.legs.map((leg) => leg.order),
      quantity,
      limit: this.manualEffect === null ? null : this.orderLimit,
      valuationAt: null,
      ivMultiplier: iv,
      range: null,
      datePercent: date ?? (iv === null ? null : 100),
      rangePercent: range,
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
    if (this.analysisGeneration !== generation) return;
    this.analysis = data;
    this.analysisError = failure;
    if (this.ticket.kind === "editing") {
      this.packageMarket = data?.market ?? null;
      this.followMidpoint();
    }
    this.checkReview();
    this.changed();
  }

  // Ticket

  private followMidpoint(): void {
    if (this.manualEffect === null) {
      this.limitText = this.packageMarket ? limitPrice(this.packageMarket.mid.price) : "";
    }
  }

  get priceEffect(): PriceEffect | null {
    return this.manualEffect ?? this.packageMarket?.mid.effect ?? null;
  }

  get orderLimit(): OrderLimit | null {
    if (this.manualEffect === null) return this.packageMarket?.mid ?? null;
    const price = parsePrice(this.limitText);
    return price === null ? null : { effect: this.manualEffect, price };
  }

  private get orderTicket(): OrderTicket | null {
    const quantity = parseQuantity(this.quantityText);
    const limit = this.orderLimit;
    if (quantity === null || limit === null) return null;
    return {
      symbol: this.symbol,
      legs: this.legs.map((leg) => leg.order),
      quantity,
      limit,
      timeInForce: this.timeInForce,
    };
  }

  get reviewReason(): string | null {
    if (!this.health) return "Reconnect to the local host.";
    if (this.legs.length === 0) return "Add at least one leg.";
    if (!this.tradingFeed) return "Wait for current quotes.";
    if (this.moveLeg) return "Wait for the leg expiration to load.";
    if (!this.orderTicket) return "Enter a positive quantity and a limit price.";
    return null;
  }

  setQuantity(text: string): void {
    this.quantityText = text;
    this.ticketChanged("The order inputs changed.");
  }

  setLimit(text: string): void {
    this.manualEffect = this.priceEffect ?? "debit";
    this.limitText = text;
    this.ticketChanged("The limit changed.");
  }

  applyPreset(limit: OrderLimit): void {
    this.manualEffect = limit.effect;
    this.limitText = limitPrice(limit.price);
    this.ticketChanged("The limit changed.");
  }

  cycleEffect(): void {
    const current = this.priceEffect;
    this.manualEffect = current === "debit" ? "credit" : current === "credit" ? "even" : "debit";
    this.ticketChanged("The price effect changed.");
  }

  toggleTimeInForce(): void {
    this.timeInForce = this.timeInForce === "day" ? "gtc" : "day";
    this.ticketChanged("Time in force changed.");
  }

  private ticketChanged(reason: string): void {
    this.invalidateReview(reason);
    this.invalidateAnalysis();
    this.changed();
  }

  private legsChanged(reason: string): void {
    this.packageMarket = null;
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
    if (this.moveLeg) {
      reason = "The leg expiration changed.";
    } else if (!this.tradingFeed) {
      reason = "Quotes are unavailable. Review the order again when they return.";
    } else if (this.health?.liveOrders !== preview.liveOrders) {
      reason = "The host's order mode changed.";
    } else if (
      this.clock.monotonic() - received >= window ||
      this.clock.wall() >= preview.reviewExpiresAt
    ) {
      reason = "The review expired. Review the order again.";
    } else if (JSON.stringify(this.orderTicket) !== requested) {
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
    const generation = this.ticketGeneration;
    this.ticket = { kind: "previewing" };
    this.ticketNote = null;
    this.changed();
    const stale = () => generation !== this.ticketGeneration || this.ticket.kind !== "previewing";
    try {
      const preview = await this.api.post<OrderPreviewResponse>(routes.ORDER_PREVIEW, { ticket });
      if (stale()) return;
      this.ticket = {
        kind: "review",
        preview,
        requested: JSON.stringify(ticket),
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
      this.showResult(data.order, idempotencyKey);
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
    void this.pollPortfolio();
  }

  private showResult(order: OrderSummary, idempotencyKey: string): void {
    this.ticket = { kind: "result", order, idempotencyKey };
    if (!isUncertain(order)) this.storage.removeItem(SENDING_PREFIX + idempotencyKey);
  }

  private pendingSends(): string[] {
    return Array.from({ length: this.storage.length }, (_, index) => this.storage.key(index)).filter(
      (key): key is string => key !== null && key.startsWith(SENDING_PREFIX),
    );
  }

  editAfterResult(): void {
    if (this.ticket.kind !== "result" || isUncertain(this.ticket.order)) return;
    this.ticket = { kind: "editing" };
    this.changed();
  }

  // Portfolio

  setTab(tab: Tab): void {
    if (this.tab !== tab) this.sort = null;
    this.tab = tab;
    this.tableError = null;
    this.panelCollapsed = false;
    this.changed();
    void this.pollPortfolio();
  }

  togglePanel(): void {
    this.panelCollapsed = !this.panelCollapsed;
    this.changed();
  }

  sortBy(column: number): void {
    const ascending = !(this.sort?.column === column && this.sort.ascending);
    this.sort = { column, ascending };
    this.changed();
  }

  togglePosition(id: string): void {
    if (!this.selectedPositions.delete(id)) this.selectedPositions.add(id);
    this.changed();
  }

  toggleExpanded(id: string): void {
    if (!this.expanded.delete(id)) this.expanded.add(id);
    this.changed();
  }

  requestLoad(symbol: string, positions: Position[], close: boolean): void {
    if (this.builderLocked) return;
    if (this.legs.length === 0) {
      this.loadPositions(symbol, positions, close);
    } else {
      this.confirmation = { kind: "load", symbol, positions, close };
      this.changed();
    }
  }

  private loadPositions(symbol: string, positions: Position[], close: boolean): void {
    const legs: Leg[] = [];
    for (const position of positions) {
      const order = close ? position.closingLeg : position.openingLeg;
      if (order) legs.push({ contract: position.contract, order });
    }
    if (legs.length === 0 || legs.length > 4 || legs.length !== positions.length) {
      this.notice = "These positions could not be loaded into a four-leg ticket.";
      this.changed();
      return;
    }
    this.changeSymbol(symbol);
    this.legs = legs;
    if (!close) this.view = "ruler";
    this.quantityText = "1";
    this.legsChanged("The builder legs changed.");
  }

  canCancel(order: OrderSummary): boolean {
    return this.health !== null && !this.accountMutation && order.cancelable;
  }

  private async cancel(orderId: string): Promise<void> {
    const order = this.openOrders?.find((candidate) => candidate.orderId === orderId);
    if (!order || !this.canCancel(order)) return;
    this.accountMutation = true;
    this.changed();
    try {
      const data = await this.api.post<CancelOrderResponse>(routes.CANCEL_ORDER, { orderId });
      this.notice = `Cancel ${title(data.cancellationState)} · ${data.order.orderId}`;
      if (!data.order.cancelable) {
        this.openOrders =
          this.openOrders?.map((entry) =>
            entry.orderId === data.order.orderId ? data.order : entry,
          ) ?? null;
      }
    } catch (error) {
      this.notice =
        error instanceof HostError && error.rejected ? error.message : UNKNOWN_CANCEL;
    }
    this.accountMutation = false;
    this.changed();
    void this.pollPortfolio();
  }

  private async changeGroups(route: string, body: unknown): Promise<void> {
    if (!this.health || this.accountMutation) return;
    this.accountMutation = true;
    this.changed();
    try {
      await this.api.post(route, body);
      this.selectedPositions.clear();
      this.accountMutation = false;
      this.setTab("groups");
    } catch (error) {
      this.accountMutation = false;
      this.notice = message(error);
      this.changed();
    }
  }

  // Confirmations

  ask(confirmation: Confirmation): void {
    this.confirmation = confirmation;
    this.changed();
  }

  dismissConfirmation(): void {
    if (this.confirmation?.kind === "symbol") this.symbolInput = this.symbol;
    this.confirmation = null;
    this.changed();
  }

  /** `input` is the text of a prompt, ignored by plain confirmations. */
  confirm(input = ""): void {
    const confirmation = this.confirmation;
    if (!confirmation) return;
    const name = input.trim();
    const needsName = confirmation.kind === "group" || confirmation.kind === "rename";
    const quantity = confirmation.kind === "legQuantity" ? parseQuantity(input) : null;
    if ((needsName && !name) || (confirmation.kind === "legQuantity" && quantity === null)) return;
    this.confirmation = null;
    switch (confirmation.kind) {
      case "symbol":
        this.changeSymbol(confirmation.symbol);
        break;
      case "cancel":
        void this.cancel(confirmation.orderId);
        break;
      case "group":
        void this.changeGroups(routes.STRATEGY_GROUPS, {
          name,
          positionIds: confirmation.positionIds,
        });
        break;
      case "rename":
        void this.changeGroups(routes.RENAME_STRATEGY_GROUP, {
          groupId: confirmation.groupId,
          name,
        });
        break;
      case "ungroup":
        void this.changeGroups(routes.UNGROUP_STRATEGY, { groupId: confirmation.groupId });
        break;
      case "legQuantity":
        this.editLeg(confirmation.index, { quantity: quantity! }, "The leg quantity changed.");
        break;
      case "reconciled":
        for (const key of this.pendingSends()) this.storage.removeItem(key);
        this.ticket = { kind: "editing" };
        break;
      case "load":
        this.loadPositions(confirmation.symbol, confirmation.positions, confirmation.close);
        break;
    }
    this.changed();
  }

  dismissNotice(): void {
    this.notice = null;
    this.changed();
  }
}

export const isUncertain = (order: OrderSummary): boolean =>
  order.submissionState === "pending" || order.submissionState === "unknown";

function message(error: unknown): string {
  return error instanceof HostError ? error.message : "The local host did not respond.";
}
