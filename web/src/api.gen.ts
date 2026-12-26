// Generated from crates/api. Do not edit.
// Regenerate: GRIDDLE_UPDATE_TYPES=1 cargo test -p griddle-api

export const PRICE_SCALE = 10000;

export const DEFAULT_CALLBACK_URL = "https://127.0.0.1:8182";

export const routes = {
  HEALTH: "/v1/health",
  EXPIRATIONS: "/v1/expirations",
  OPTION_CHAIN: "/v1/chain",
  QUOTES: "/v1/quotes",
  ANALYZE: "/v1/analyze",
  ORDER_PREVIEW: "/v1/trades/preview",
  ORDER_SUBMIT: "/v1/trades/submit",
  ANALYZE_BATCH: "/v1/trades/batch/analyze",
  BATCH_PREVIEW: "/v1/trades/batch/preview",
  BATCH_SUBMIT: "/v1/trades/batch/submit",
  OPEN_ORDERS: "/v1/orders/open",
  ORDER_HISTORY: "/v1/orders/history",
  CANCEL_ORDER: "/v1/orders/cancel",
  IMPORT_ORDERS: "/v1/orders/import",
  STRATEGIES: "/v1/strategies",
  STRATEGY_ACCOUNT: "/v1/strategies/account",
  TRACKED_POSITIONS: "/v1/tracked-positions",
  ANALYZE_POSITION: "/v1/tracked-positions/analyze",
  ROLL_POSITION: "/v1/tracked-positions/roll",
  POSITION_PRICE_HISTORY: "/v1/tracked-positions/prices",
  ASSIGN_ORDER: "/v1/tracked-positions/assign",
  POSITION_STRATEGY: "/v1/tracked-positions/strategy",
  POSITIONS: "/v1/positions",
  STRATEGY_GROUPS: "/v1/strategy-groups",
  RENAME_STRATEGY_GROUP: "/v1/strategy-groups/rename",
  UNGROUP_STRATEGY: "/v1/strategy-groups/ungroup",
  TOKEN: "/v1/token",
  TOKEN_APP: "/v1/token/app",
  TOKEN_EXPORT: "/v1/token/export",
  TOKEN_AUTO_REFRESH: "/v1/token/auto-refresh",
  SIGN_IN: "/v1/schwab/sign-in",
  SIGN_IN_REDIRECT: "/v1/schwab/sign-in/redirect",
  SCHWAB_CREDENTIALS: "/v1/schwab/credentials",
  SCHWAB_ACCOUNTS: "/v1/schwab/accounts",
  SECRETS: "/v1/secrets",
  JOBS: "/v1/jobs",
  JOB_HISTORY: "/v1/jobs/history",
  JOB_SCHEDULE: "/v1/jobs/schedule",
  RUN_JOB: "/v1/jobs/run",
  RENAME_JOB: "/v1/jobs/rename",
  SESSION: "/v1/session",
  LOGIN_CODE: "/v1/login-code",
} as const;

export type AddAppRequest = { appKey: SecretText, appSecret: SecretText, remember: boolean, };

export type AnalyzePositionRequest = { positionId: string,
/**
 * The host chooses one when this is omitted or unavailable: with drafts
 * `combined`, or `order` when nothing would be left, and otherwise
 * `current` or `entry`.
 */
view: PositionView | null,
/**
 * The new orders under consideration, valued together.
 */
drafts: Array<PositionDraft>, ivMultiplier: number | null,
/**
 * Valuation this far from now (0) to the front expiry (100).
 */
datePercent: number | null,
/**
 * Chart this many percent either side of spot.
 */
rangePercent: number | null, table: TableSize | null, };

export type AnalyzePositionResponse = {
/**
 * The view that was valued. None when `views` is empty.
 */
view: PositionView | null,
/**
 * The views available, in display order.
 */
views: Array<PositionView>,
/**
 * The net contracts of `view`.
 */
contracts: Array<NetContract>,
/**
 * Its market and limit fields are present only for the `order` view.
 */
analysis: AnalyzeResponse | null,
/**
 * The whole position's result when the draft closes every contract.
 */
closedProfitLossCents: number | null,
/**
 * What the payoff leaves out, or why it is unknown.
 */
warnings: Array<string>, };

export type AnalyzeRequest = { symbol: string, legs: Array<OrderLeg>, quantity: number, limit: OrderLimit | null, valuationAt: number | null, ivMultiplier: number | null, range: SpotRange | null,
/**
 * Valuation this far from now (0) to the front expiry (100).
 * Not with `valuationAt`.
 */
datePercent?: number | null,
/**
 * Chart this many percent either side of spot. Not with `range`.
 */
rangePercent?: number | null,
/**
 * Also value a date by price table over the chart range.
 */
table?: TableSize | null, };

export type AnalyzeResponse = { asOf: number | null, frontExpiryAt: number | null,
/**
 * Positive is a debit, negative is a credit.
 */
netDebitCents: number | null, maxProfit: PayoffBound | null, maxLoss: PayoffBound | null,
/**
 * At the front expiry. An empty list means the known curve has none.
 */
breakevens: Array<Breakeven> | null, curves: Array<PayoffCurve>, strategyType: StrategyType | null,
/**
 * True for modeled front-expiry risk.
 */
estimated: boolean,
/**
 * Mean leg IV after the multiplier, in basis points (1130 = 11.3%).
 */
averageIvBps: number | null,
/**
 * Current package prices per reduced strategy unit; None if any leg quote is unusable.
 */
market: PackageMarket | null,
/**
 * Cash for the whole order at the live executable side. Positive is a debit.
 */
naturalDebitCents?: number | null,
/**
 * Cash and direction constraints for a limit on these legs.
 */
limitPricing?: LimitPricing | null,
/**
 * Each leg's midpoint, else its mark, in the request's order.
 */
legMarks: Array<number | null>,
/**
 * Request limit minus package mid, signed with debit positive.
 */
limitVsMid: number | null,
/**
 * Risk-neutral probability, 0 to 1, of a profit at the front expiry.
 */
chanceOfProfit: number | null,
/**
 * Position totals now, after the IV multiplier.
 */
greeks: PositionGreeks | null,
/**
 * Half-width of the chart and table around spot, requested or fitted.
 */
rangePercent: number | null, table: PayoffTable | null, };

export type ApiError = { code: ErrorCode, message: string, };

export type AppCredentialsSource = "none" | "entered" | "saved" | "unreadable";

export type AuthState = "authorized" | "authorizationRequired" | "unavailable";

export type AuthStatus = { state: AuthState, accessTokenExpiresAt: number | null, refreshTokenExpiresAt: number | null, };

export type AutoRefreshRequest = { enabled: boolean, };

export type Breakeven = { "kind": "point", spot: number, } | { "kind": "interval", low: number, high: number | null, };

export type CancelOrderRequest = {
/**
 * Local order ID.
 */
orderId: string, };

export type CancelOrderResponse = { cancellationState: CancellationState, order: OrderSummary, };

export type CancellationState = "pending" | "confirmed" | "rejected" | "unknown";

export type ChainContract = { contract: OptionContract, quote: Quote | null, };

export type ContractLeg = { contract: OptionContract, order: OrderLeg, };

export type CreateStrategyGroupRequest = { name: string, positionIds: Array<string>, };

export type CurveKind = "current" | "projected" | "later" | "frontExpiry";

export type CurvePoint = { spot: number, profitLossCents: number | null, };

export type ErrorCode = "invalidHost" | "unauthorized" | "invalidRequest" | "notFound" | "conflict" | "previewExpired" | "previewStale" | "brokerAuthRequired" | "brokerUnavailable" | "rateLimited" | "internal";

export type Expiration = { key: ExpirationKey, settlementAt: number | null, daysToExpiration: number | null, };

export type ExpirationKey = {
/**
 * ET market date in YYYY-MM-DD.
 */
date: string, root: string, settlement: Settlement, };

export type ExpirationsRequest = { symbol: string, };

export type ExpirationsResponse = { symbol: string, expirations: Array<Expiration>, };

export type ExportTokenResponse = {
/**
 * The token JSON text that `SetTokenRequest` takes.
 */
token: SecretText, };

export type FeedStatus = "live" | "delayed" | "stale" | "offline" | "unknown";

export type HealthResponse = { auth: AuthStatus, stream: StreamStatus, };

export type Instruction = "buyToOpen" | "sellToOpen" | "buyToClose" | "sellToClose";

export type Job = { id: JobId, jobId: string, name: string,
/**
 * Runs on its schedule. For `tokenRefresh` this is the `autoRefresh` setting.
 */
enabled: boolean, running: boolean, intervalSeconds: JobSetting,
/**
 * What the job cannot run on its schedule without; null when it can.
 */
waitingFor: JobNeed | null,
/**
 * Null while paused or waiting, or before the first scheduled run.
 */
nextRunAt: number | null, lastRun: JobRun | null, };

export type JobHistoryRequest = { job: JobKey, };

export type JobHistoryResponse = { runs: Array<JobRun>, };

export type JobId = "orderTracking" | "tokenRefresh" | "telemetryCleanup" | "positionPriceCapture";

export type JobKey = JobId | string;

export type JobOutcome = "succeeded" | "failed" | "skipped";

export type JobRun = { id: number, runId: string,
/**
 * Retained occurrences grouped with this run, newest first.
 */
runIds: Array<string>, trigger: JobTrigger, outcome: JobOutcome, summary: string,
/**
 * When the first run of this entry started.
 */
startedAt: number,
/**
 * When the latest one started.
 */
lastStartedAt: number,
/**
 * How many runs this entry stands for.
 */
runs: number,
/**
 * Of the latest run, as are `steps`.
 */
durationMs: number, steps: Array<JobStep>, };

export type JobScheduleRequest = { job: JobKey, enabled: boolean | null, intervalSeconds: number | null, };

export type JobNeed = "connection" | "appCredentials" | "signIn" | "marketClosed" | "marketHours";

export type JobSetting = { value: number, min: number, max: number, };

export type JobStep = { at: number, error: boolean, message: string, };

export type JobTrigger = "scheduled" | "manual" | "onDemand";

export type JobsResponse = { jobs: Array<Job>, };

export type LimitPricing = {
/**
 * Dollars per premium point per reduced spread, if the same for every leg.
 */
cashMultiplier: number | null,
/**
 * Effects compatible with the actual buy and sell instructions.
 */
effects: Array<PriceEffect>,
/**
 * A direction determined from the legs alone, if there is one.
 */
directionWithoutQuotes: PriceEffect | null, };

export type LoginCodeResponse = { code: SecretText, expiresAt: number, };

export type OpenOrdersResponse = { orders: Array<OrderSummary>, };

export type OptionChainRequest = { symbol: string,
/**
 * ET market date in YYYY-MM-DD.
 */
date: string, root: string, settlement: Settlement, };

export type OptionChainResponse = { symbol: string, expiration: Expiration, capturedAt: number, underlyingQuote: Quote | null, contracts: Array<ChainContract>, };

export type OptionContract = {
/**
 * Padded OSI symbol.
 */
symbol: string, expiration: Expiration, strike: number, right: OptionRight, multiplier: number | null, priceTick: number | null, };

export type OptionRight = "call" | "put";

export type OrderExecution = "limit" | "market" | "stop";

export type OrderFill = { fillId: string | null, symbol: string | null, instruction: Instruction | null,
/**
 * Quantity in contracts for this execution leg.
 */
quantity: number | null, price: number | null, filledAt: number | null, };

export type OrderHistoryRequest = { fromEnteredAt: number | null, toEnteredAt: number | null, limit: number | null, };

export type OrderHistoryResponse = { orders: Array<OrderSummary>, };

export type OrderLeg = {
/**
 * Padded OSI symbol.
 */
symbol: string,
/**
 * Positive contracts per strategy unit.
 */
quantity: number, instruction: Instruction, };

export type OrderLimit = { effect: PriceEffect,
/**
 * Nonnegative price per strategy unit in fixed-point units.
 */
price: number, };

export type OrderPreviewRequest = { ticket: OrderTicket, trade: TradeIntent, };

export type OrderPreviewResponse = { previewId: string, createdAt: number, expiresAt: number,
/**
 * When a review of this preview must be abandoned; at most `expires_at`.
 * Previews saved before this field read as already expired.
 */
reviewExpiresAt: number, trade: TradeIntent, schwabStrategyType: string | null, accountLastFour?: string | null, ticket: OrderTicket,
/**
 * The natural-side estimate of a market order. It prices a Paper fill only
 * when the preview allows submission.
 */
marketEstimate?: OrderLimit | null,
/**
 * A read-only preview cannot be submitted, even after market data refreshes.
 */
submitBlockedReason?: string | null, strategyType: StrategyType,
/**
 * Positive is a debit, negative is a credit.
 */
netDebitCents: number | null, feesCents: number | null,
/**
 * Signed change in available buying power.
 */
buyingPowerChangeCents: number | null, maxProfit: PayoffBound | null, maxLoss: PayoffBound | null, estimated: boolean,
/**
 * Human-readable cautions to show before submit, e.g. debit/credit opposite the market.
 */
warnings: Array<string>, };

export type OrderStatus = "new" | "accepted" | "queued" | "working" | "pending" | "pendingCancel" | "partiallyFilled" | "filled" | "canceled" | "rejected" | "expired" | "replaced" | "unknown";

export type OrderSummary = {
/**
 * Local order ID.
 */
orderId: string, brokerOrderId: string | null, tradeMode: TradeMode, positionId: string | null, strategyId: string | null, orderRole: OrderRole | null, imported: boolean, schwabStrategyType: string | null, brokerOrderType: string | null, brokerDuration: string | null, brokerPrice: number | null, enteredAt: number | null, strategyType: StrategyType | null, ticket: OrderTicket, submissionState: SubmissionState, status: OrderStatus | null, rawStatus: string | null, statusMessage: string | null,
/**
 * Quantities refer to strategy units.
 */
filledQuantity: number | null, remainingQuantity: number | null, midpoint: number | null,
/**
 * Net per strategy unit, without a sign.
 */
averageFillPrice: number | null,
/**
 * Whether a Paper market fill paid or received `average_fill_price`.
 */
fillEffect?: PriceEffect | null,
/**
 * Each ticket leg's mark when the order was reviewed. Empty for an
 * imported order and one saved before this field.
 */
legMarks: Array<number | null>, fills: Array<OrderFill>,
/**
 * The order's status still allows a cancel request.
 */
cancelable: boolean, };

export type OrderTicket = { symbol: string, legs: Array<OrderLeg>,
/**
 * Positive number of strategy units. The host divides leg quantities by their GCD
 * and multiplies this by it; `limit` is per reduced unit.
 */
quantity: number,
/**
 * Required for a limit order. Market and stop orders omit it.
 */
limit: OrderLimit | null,
/**
 * The option premium that triggers a single-leg stop, in fixed-point units.
 */
stopPrice?: number | null,
/**
 * Omission means limit, including for old stored tickets.
 */
execution?: OrderExecution | null, timeInForce: TimeInForce, };

export type PackageMarket = {
/**
 * Crossing the market on every leg.
 */
natural: OrderLimit, mid: OrderLimit,
/**
 * Joining the near side on every leg.
 */
passive: OrderLimit,
/**
 * Lower side of the quoted package: passive for a debit, natural for a credit.
 */
bid: OrderLimit,
/**
 * Upper side of the quoted package.
 */
ask: OrderLimit,
/**
 * A leg's quote is old, as while the market is closed. Such prices can
 * guide a limit but cannot price a market order.
 */
stale: boolean, };

export type PayoffBound = { "kind": "finite", cents: number, } | { "kind": "unbounded" };

export type PayoffCurve = { kind: CurveKind, valuationAt: number, estimated: boolean,
/**
 * Where the curve crosses zero, None when it is unknown. A curve before
 * the front expiry gives only the crossings within its points.
 */
breakevens: Array<Breakeven> | null, points: Array<CurvePoint>, };

export type PayoffTable = {
/**
 * Valuation instants, ascending, from now to the front expiry.
 */
dates: Array<number>,
/**
 * Highest spot first.
 */
rows: Array<PayoffTableRow>, };

export type PayoffTableRow = { spot: number,
/**
 * One per date.
 */
profitLossCents: Array<number | null>, };

export type PositionGreeks = {
/**
 * Per point of the underlying.
 */
delta: number,
/**
 * Change in delta per point.
 */
gamma: number,
/**
 * Per calendar day.
 */
theta: number,
/**
 * Per volatility point.
 */
vega: number,
/**
 * Per percentage point of the interest rate.
 */
rho: number, };

export type PositionLegPrice = { symbol: string,
/**
 * Positive for long and negative for short.
 */
quantity: number, bid: number | null, ask: number | null, last: number | null, mark: number | null, quoteAt: number | null, feed: FeedStatus, };

export type PositionPriceHistoryRequest = { positionId: string,
/**
 * Exclusive UTC capture time from the preceding page.
 */
before: number | null, limit: number | null, };

export type PositionPriceHistoryResponse = { samples: Array<PositionPriceSample>, nextBefore: number | null, };

export type PositionPriceSample = { capturedAt: number, runId: string, legs: Array<PositionLegPrice>, };

export type TableSize = {
/**
 * Odd, 5 to 41, so that the middle row is the current spot.
 */
rows: number,
/**
 * The most dates to return, 2 to 16.
 */
columns: number, };

export type Position = { positionId: string, underlyingSymbol: string, contract: OptionContract,
/**
 * Positive for long and negative for short.
 */
quantity: number, averagePrice: number | null, mark: number | null, profitLossCents: number | null, profitLossPercent: number | null, delta: number | null, theta: number | null,
/**
 * The leg that opens this holding in a ticket.
 */
openingLeg: OrderLeg | null,
/**
 * The leg that closes this holding in a ticket.
 */
closingLeg: OrderLeg | null, };

export type PositionsResponse = { positions: Array<Position>, };

export type PriceEffect = "debit" | "credit" | "even";

export type Quote = { symbol: string, bid: number | null, ask: number | null, last: number | null, mark: number | null,
/**
 * Spot for display and strike snapping: last, else mark, else midpoint.
 */
price: number | null, change: number | null,
/**
 * Percentage points, e.g. 0.13 represents 0.13%.
 */
changePercent: number | null,
/**
 * Volatility as a fraction, e.g. 0.113 represents 11.3%.
 */
impliedVolatility: number | null, delta: number | null, theta: number | null, gamma: number | null, vega: number | null, rho: number | null, volume: number | null, openInterest: number | null, quoteAt: number | null, feed: FeedStatus, };

export type QuotesRequest = {
/**
 * Comma-separated underlying and/or option symbols in a GET query.
 */
symbols: string, };

export type QuotesResponse = { capturedAt: number, quotes: Array<Quote>, unavailableSymbols: Array<string>, };

export type RefreshAttempt = { at: number, outcome: RefreshOutcome, };

export type RefreshOutcome = "succeeded" | "rejected" | "authorizationRequired" | "failed";

export type RenameStrategyGroupRequest = { groupId: string, name: string, };

export type RenameJobRequest = { job: JobKey, name: string, };

export type RollPositionRequest = { positionId: string,
/**
 * Only what is still held of this order.
 */
orderId: string | null,
/**
 * ET market date in YYYY-MM-DD. The next one listed when omitted.
 */
date: string | null, };

export type RollPositionResponse = { expiration: Expiration,
/**
 * The closing legs, then in the same order the ones that replace them.
 */
legs: Array<ContractLeg>, };

export type RunJobRequest = { job: JobKey, };

export type SchwabAccount = { id: string, lastFour: string, };

export type SchwabAccounts = { accounts: Array<SchwabAccount>,
/**
 * Effective account, including automatic selection for a sole account.
 */
defaultId: string | null, locked: boolean,
/**
 * The first linked account is in use because there is no saved or pinned choice.
 */
automatic: boolean, };

export type SelectSchwabAccount = { accountId: string, };

export type SaveSecretRequest = { provider: SecretProvider, value: SecretText, };

export type SecretProvider = "openAi" | "anthropic" | "xai" | "jev" | "alphaVantage";

export type SecretState = "missing" | "saved" | "unreadable";

export type SecretStatus = { provider: SecretProvider, state: SecretState, };

export type SecretText = string;

export type SessionRequest = {
/**
 * Single-use login code from the URL fragment.
 */
code: SecretText, };

export type SessionResponse = { sessionToken: SecretText, };

export type SetTokenRequest = {
/**
 * The token JSON text as pasted.
 */
token: SecretText,
/**
 * Enables refresh. Give both or neither.
 */
appKey: SecretText | null, appSecret: SecretText | null,
/**
 * Save the connection and app credentials on this computer after Schwab accepts them.
 */
remember: boolean, };

export type Settlement = "am" | "pm";

export type SignInRedirectRequest = { redirectUrl: SecretText, };

export type SignInRequest = {
/**
 * Give both, or neither to use the ones the host holds or has saved.
 */
appKey: SecretText | null, appSecret: SecretText | null,
/**
 * Save the connection and app credentials once Schwab has accepted them.
 */
remember: boolean,
/**
 * Exactly as registered on the Schwab app: loopback https, no trailing slash.
 */
callbackUrl: string, };

export type SignInResponse = {
/**
 * Schwab's authorization page. It carries the app key.
 */
authorizeUrl: SecretText, expiresAt: number, };

export type SpotRange = { low: number, high: number, };

export type StrategyGroup = { groupId: string, name: string, symbol: string, strategyType: StrategyType | null, legs: Array<Position>, openedAt: number | null, daysToExpiration: number | null,
/**
 * Positive is a debit, negative is a credit.
 */
netCostCents: number | null, valueCents: number | null, profitLossCents: number | null, profitLossPercent: number | null, };

export type StrategyGroupResponse = { group: StrategyGroup, };

export type StrategyGroupsResponse = { groups: Array<StrategyGroup>, };

export type StrategyType = "single" | "vertical" | "calendar" | "diagonal" | "straddle" | "strangle" | "doubleDiagonal" | "ironCondor" | "unbalancedIronCondor" | "butterfly" | "unbalancedButterfly" | "condor" | "unbalancedCondor" | "custom";

export type StreamState = "idle" | "connecting" | "connected" | "disconnected";

export type StreamStatus = { state: StreamState, lastQuoteAt: number | null, };

export type SubmissionState = "pending" | "paper" | "accepted" | "rejected" | "unknown";

export type SubmitOrderRequest = { previewId: string, idempotencyKey: string, };

export type SubmitOrderResponse = { order: OrderSummary, positionId: string | null, };

export type TimeInForce = "day" | "gtc";

export type TokenStatus = {
/**
 * Changes whenever a token is set or removed.
 */
connectionId: string,
/**
 * A Schwab token is held in host memory.
 */
connected: boolean, accessIssuedAt: number | null, accessExpiresAt: number | null, refreshIssuedAt: number | null, refreshExpiresAt: number | null,
/**
 * When broker access ends; None when there is no usable token.
 */
validUntil: number | null,
/**
 * When to start warning about `valid_until`.
 */
warnAt: number | null,
/**
 * The access token can be refreshed automatically.
 */
refreshAvailable: boolean, appCredentials: AppCredentialsSource,
/**
 * App credentials are saved on this computer.
 */
savedCredentials: boolean,
/**
 * The current grant was saved in the user's encrypted store.
 */
savedSession: boolean,
/**
 * A saved token could not be deleted. Retry before restarting.
 */
savedSessionCleanupPending: boolean, lastRefresh: RefreshAttempt | null,
/**
 * A pending sign-in expires at this time.
 */
signInExpiresAt: number | null,
/**
 * Why the last sign-in did not connect.
 */
signInError: string | null,
/**
 * The host refreshes the access token before it expires, when it can.
 * The user's setting, whatever token is connected.
 */
autoRefresh: boolean,
/**
 * How often that refresh runs.
 */
autoRefreshSeconds: number, };

export type UngroupStrategyRequest = { groupId: string, };

export type AssignOrderRequest = { positionId: string, orderId: string, role: OrderRole | null, };

export type CreateTrackedPositionRequest = { name: string, symbol: string, mode: TradeMode, strategyId: string | null, };

export type ImportOrdersRequest = {
/**
 * Inclusive ET calendar dates in YYYY-MM-DD. Omit the end for today.
 */
from: string, to: string | null, };

export type ImportOrdersResponse = { orders: Array<OrderSummary>, skipped: number, truncated: boolean, };

export type AnalyzeBatchRequest = { symbol: string, drafts: Array<PositionDraft>, ivMultiplier: number | null,
/**
 * Valuation this far from now (0) to the front expiry (100).
 */
datePercent: number | null,
/**
 * Chart this many percent either side of spot.
 */
rangePercent: number | null, table: TableSize | null, };

export type BatchOrder = { "kind": "sent", order: OrderSummary, } | { "kind": "unsent", reason: string, };

export type BatchPreviewRequest = {
/**
 * In the order they are to be sent.
 */
tickets: Array<OrderTicket>, mode: TradeMode, strategyId: string | null,
/**
 * Submitting creates a position when this is omitted.
 */
positionId: string | null, };

export type BatchPreviewResponse = { batchId: string, createdAt: number, expiresAt: number,
/**
 * When a review of this batch must be abandoned; at most `expiresAt`.
 */
reviewExpiresAt: number,
/**
 * Each order on its own, in the order they will be sent.
 */
orders: Array<OrderPreviewResponse>,
/**
 * All orders together. Positive is a debit, negative is a credit.
 */
netDebitCents: number | null, maxProfit: PayoffBound | null, maxLoss: PayoffBound | null, estimated: boolean,
/**
 * Cautions about the orders together. Each order also has its own.
 */
warnings: Array<string>, };

export type SubmitBatchRequest = { batchId: string, idempotencyKey: string, };

export type SubmitBatchResponse = { positionId: string,
/**
 * One for each order of the batch, in the order they were to be sent.
 */
orders: Array<BatchOrder>, };

export type OrderRole = "opening" | "adjustment" | "closing";

export type LegPrice = { price: number | null,
/**
 * The leg's mark when the order was reviewed, not an execution.
 */
estimated: boolean, };

export type NetContract = {
/**
 * Padded OSI symbol.
 */
symbol: string,
/**
 * Positive for long and negative for short.
 */
quantity: number, };

export type PositionContract = { symbol: string,
/**
 * Positive for long and negative for short.
 */
quantity: number, contract: OptionContract | null, expired: boolean, closingLeg: OrderLeg | null, };

export type PositionDraft = { legs: Array<OrderLeg>, quantity: number,
/**
 * Per reduced strategy unit. The legs' marks price the draft without one.
 */
limit: OrderLimit | null, };

export type PositionOrder = { role: OrderRole, order: OrderSummary,
/**
 * Whole strategy units confirmed filled. None when the fills are unclear.
 */
filledUnits: number | null,
/**
 * Cash of the confirmed fills: positive was paid, negative was received.
 * None without a fill or when a fill price is missing.
 */
netDebitCents: number | null,
/**
 * The last recorded execution.
 */
filledAt: number | null,
/**
 * One per ticket leg, in the ticket's order.
 */
legPrices: Array<LegPrice>,
/**
 * Closes what the position still holds of this order's opening legs, in
 * contracts. Closing fills count against the oldest order first.
 */
closingLegs: Array<OrderLeg>, };

export type PositionState = "pending" | "open" | "closed" | "expired" | "unfilled" | "unknown";

export type PositionSummary = {
/**
 * The shape and size of the filled opening and adjustment orders.
 */
strategyType: StrategyType | null, units: number | null,
/**
 * Cash of those orders: positive was paid, negative was received.
 */
entryDebitCents: number | null,
/**
 * Cash of the filled closing orders: positive was received.
 */
exitCreditCents: number | null,
/**
 * The held contracts at their marks. Positive could be sold.
 */
valueCents: number | null,
/**
 * Final once the position is closed. Before that it includes the value of
 * the held contracts, and is unknown while one has expired unsettled.
 */
profitLossCents: number | null,
/**
 * Of the entry cash.
 */
profitLossPercent: number | null,
/**
 * Of the entry orders at expiration. None when they expire on different dates.
 */
maxProfit: PayoffBound | null, maxLoss: PayoffBound | null,
/**
 * Share-equivalent dollars per point, and dollars per day, of the held contracts.
 */
delta: number | null, theta: number | null, openedAt: number | null,
/**
 * Set once the position is closed.
 */
closedAt: number | null,
/**
 * Calendar days in ET from the first fill until the close, or until now.
 */
daysInTrade: number | null,
/**
 * Until the held contracts' nearest expiration.
 */
daysToExpiration: number | null,
/**
 * The oldest mark behind `value_cents`.
 */
markedAt: number | null,
/**
 * The least current feed behind `value_cents`.
 */
markFeed: FeedStatus | null, };

export type PositionView = "current" | "entry" | "closing" | "order" | "combined";

export type SavePositionStrategyRequest = { positionId: string, strategyId: string | null, };

export type SaveStrategyRequest = { strategyId: string | null, name: string, };

export type SaveStrategyAccountRequest = { strategyId: string, account: StrategyAccountSelection, };

export type StrategyAccountSelection = { "kind": "default" } | { "kind": "linked", accountId: string, };

export type Strategy = { strategyId: string, name: string,
/**
 * An override for new Live trades. Omitted when the default applies.
 */
accountId?: string | null, };

export type TrackedPosition = { positionId: string, strategyId: string | null, name: string, symbol: string, mode: TradeMode, createdAt: number, state: PositionState,
/**
 * Remaining contracts from recorded executions, if known.
 */
contracts: Array<PositionContract> | null, orders: Array<PositionOrder>,
/**
 * The legs of each order that closes the position, in contracts. One order
 * when four legs are enough. Each contract is in one of them only.
 */
closingOrders: Array<Array<OrderLeg>>,
/**
 * Marks are read only when positions are listed.
 */
summary: PositionSummary, };

export type TradeIntent = {
/**
 * An immutable choice reviewed with the order.
 */
mode: TradeMode,
/**
 * When omitted, a position assignment infers its role from the leg instructions.
 */
role: OrderRole | null, strategyId: string | null, positionId: string | null, };

export type TradeMode = "paper" | "live";
