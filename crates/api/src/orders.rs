use crate::{
    MoneyCents, OptionContract, PayoffBound, Price, StrategyType, TradeIntent, TradeMode,
    UnixMillis,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct OrderLeg {
    /// Padded OSI symbol.
    pub symbol: String,
    /// Positive contracts per strategy unit.
    pub quantity: u32,
    pub instruction: Instruction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum Instruction {
    BuyToOpen,
    SellToOpen,
    BuyToClose,
    SellToClose,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct OrderLimit {
    pub effect: PriceEffect,
    /// Nonnegative price per strategy unit in fixed-point units.
    pub price: Price,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum PriceEffect {
    Debit,
    Credit,
    Even,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum TimeInForce {
    Day,
    Gtc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum OrderExecution {
    Limit,
    Market,
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct OrderTicket {
    pub symbol: String,
    pub legs: Vec<OrderLeg>,
    /// Positive number of strategy units. The host divides leg quantities by their GCD
    /// and multiplies this by it; `limit` is per reduced unit.
    pub quantity: u32,
    /// Required for a limit order. Market and stop orders omit it.
    pub limit: Option<OrderLimit>,
    /// The option premium that triggers a single-leg stop, in fixed-point units.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional = nullable))]
    pub stop_price: Option<Price>,
    /// Omission means limit, including for old stored tickets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional = nullable))]
    pub execution: Option<OrderExecution>,
    pub time_in_force: TimeInForce,
}

impl OrderTicket {
    pub fn is_market(&self) -> bool {
        self.execution == Some(OrderExecution::Market)
    }

    pub fn is_stop(&self) -> bool {
        self.execution == Some(OrderExecution::Stop)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct OrderPreviewRequest {
    pub ticket: OrderTicket,
    #[serde(default)]
    pub trade: TradeIntent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct OrderPreviewResponse {
    pub preview_id: String,
    pub created_at: UnixMillis,
    pub expires_at: UnixMillis,
    /// When a review of this preview must be abandoned; at most `expires_at`.
    /// Previews saved before this field read as already expired.
    #[serde(default)]
    pub review_expires_at: UnixMillis,
    #[serde(default)]
    pub trade: TradeIntent,
    #[serde(default)]
    pub schwab_strategy_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional = nullable))]
    pub account_last_four: Option<String>,
    pub ticket: OrderTicket,
    /// The natural-side estimate of a market order. It prices a Paper fill only
    /// when the preview allows submission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional = nullable))]
    pub market_estimate: Option<OrderLimit>,
    /// A read-only preview cannot be submitted, even after market data refreshes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional = nullable))]
    pub submit_blocked_reason: Option<String>,
    pub strategy_type: StrategyType,
    /// Positive is a debit, negative is a credit.
    pub net_debit_cents: Option<MoneyCents>,
    pub fees_cents: Option<MoneyCents>,
    /// Signed change in available buying power.
    pub buying_power_change_cents: Option<MoneyCents>,
    pub max_profit: Option<PayoffBound>,
    pub max_loss: Option<PayoffBound>,
    pub estimated: bool,
    /// Human-readable cautions to show before submit, e.g. debit/credit opposite the market.
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SubmitOrderRequest {
    pub preview_id: String,
    pub idempotency_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SubmitOrderResponse {
    pub order: OrderSummary,
    pub position_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct OpenOrdersResponse {
    pub orders: Vec<OrderSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct OrderHistoryRequest {
    pub from_entered_at: Option<UnixMillis>,
    pub to_entered_at: Option<UnixMillis>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct OrderHistoryResponse {
    pub orders: Vec<OrderSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct CancelOrderRequest {
    /// Local order ID.
    pub order_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct CancelOrderResponse {
    pub cancellation_state: CancellationState,
    pub order: OrderSummary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum CancellationState {
    Pending,
    Confirmed,
    Rejected,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum SubmissionState {
    Pending,
    #[cfg_attr(not(test), serde(alias = "dryRun"))]
    Paper,
    Accepted,
    Rejected,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum OrderStatus {
    New,
    Accepted,
    Queued,
    Working,
    Pending,
    PendingCancel,
    PartiallyFilled,
    Filled,
    Canceled,
    Rejected,
    Expired,
    Replaced,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct OrderSummary {
    /// Local order ID.
    pub order_id: String,
    pub broker_order_id: Option<String>,
    #[serde(default = "live_trade")]
    pub trade_mode: TradeMode,
    pub position_id: Option<String>,
    pub strategy_id: Option<String>,
    pub order_role: Option<crate::OrderRole>,
    #[serde(default)]
    pub imported: bool,
    #[serde(default)]
    pub schwab_strategy_type: Option<String>,
    #[serde(default)]
    pub broker_order_type: Option<String>,
    #[serde(default)]
    pub broker_duration: Option<String>,
    #[serde(default)]
    pub broker_price: Option<Price>,
    pub entered_at: Option<UnixMillis>,
    pub strategy_type: Option<StrategyType>,
    pub ticket: OrderTicket,
    pub submission_state: SubmissionState,
    pub status: Option<OrderStatus>,
    pub raw_status: Option<String>,
    pub status_message: Option<String>,
    /// Quantities refer to strategy units.
    pub filled_quantity: Option<u32>,
    pub remaining_quantity: Option<u32>,
    pub midpoint: Option<Price>,
    /// Net per strategy unit, without a sign.
    pub average_fill_price: Option<Price>,
    /// Whether a Paper market fill paid or received `average_fill_price`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional = nullable))]
    pub fill_effect: Option<PriceEffect>,
    /// Each ticket leg's mark when the order was reviewed. Empty for an
    /// imported order and one saved before this field.
    #[serde(default)]
    pub leg_marks: Vec<Option<Price>>,
    pub fills: Vec<OrderFill>,
    /// The order's status still allows a cancel request.
    #[serde(default)]
    pub cancelable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct OrderFill {
    pub fill_id: Option<String>,
    pub symbol: Option<String>,
    pub instruction: Option<Instruction>,
    /// Quantity in contracts for this execution leg.
    pub quantity: Option<u32>,
    pub price: Option<Price>,
    pub filled_at: Option<UnixMillis>,
}

fn live_trade() -> TradeMode {
    TradeMode::Live
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PositionsResponse {
    pub positions: Vec<Position>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Position {
    pub position_id: String,
    pub underlying_symbol: String,
    pub contract: OptionContract,
    /// Positive for long and negative for short.
    pub quantity: i64,
    pub average_price: Option<Price>,
    pub mark: Option<Price>,
    pub profit_loss_cents: Option<MoneyCents>,
    pub profit_loss_percent: Option<f64>,
    pub delta: Option<f64>,
    pub theta: Option<f64>,
    /// The leg that opens this holding in a ticket.
    pub opening_leg: Option<OrderLeg>,
    /// The leg that closes this holding in a ticket.
    pub closing_leg: Option<OrderLeg>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct StrategyGroupsResponse {
    pub groups: Vec<StrategyGroup>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct StrategyGroup {
    pub group_id: String,
    pub name: String,
    pub symbol: String,
    pub strategy_type: Option<StrategyType>,
    pub legs: Vec<Position>,
    pub opened_at: Option<UnixMillis>,
    pub days_to_expiration: Option<u32>,
    /// Positive is a debit, negative is a credit.
    pub net_cost_cents: Option<MoneyCents>,
    pub value_cents: Option<MoneyCents>,
    pub profit_loss_cents: Option<MoneyCents>,
    pub profit_loss_percent: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct CreateStrategyGroupRequest {
    pub name: String,
    pub position_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct RenameStrategyGroupRequest {
    pub group_id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct UngroupStrategyRequest {
    pub group_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct StrategyGroupResponse {
    pub group: StrategyGroup,
}
