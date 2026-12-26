use serde::{Deserialize, Serialize};

use crate::{
    FeedStatus, MoneyCents, OptionContract, OrderLeg, OrderSummary, PayoffBound, Price,
    StrategyType, UnixMillis,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Copy, Default)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum TradeMode {
    #[default]
    Paper,
    Live,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Copy)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum OrderRole {
    Opening,
    Adjustment,
    Closing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Copy)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum PositionState {
    Pending,
    Open,
    Closed,
    Expired,
    Unfilled,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct TradeIntent {
    /// An immutable choice reviewed with the order.
    #[serde(default)]
    pub mode: TradeMode,
    /// When omitted, a position assignment infers its role from the leg instructions.
    pub role: Option<OrderRole>,
    pub strategy_id: Option<String>,
    pub position_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Strategy {
    pub strategy_id: String,
    pub name: String,
    /// An override for new Live trades. Omitted when the default applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional = nullable))]
    pub account_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SaveStrategyAccountRequest {
    pub strategy_id: String,
    pub account: StrategyAccountSelection,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum StrategyAccountSelection {
    Default,
    Linked {
        #[serde(rename = "accountId")]
        account_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SaveStrategyRequest {
    pub strategy_id: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct CreateTrackedPositionRequest {
    pub name: String,
    pub symbol: String,
    pub mode: TradeMode,
    pub strategy_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SavePositionStrategyRequest {
    pub position_id: String,
    pub strategy_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct AssignOrderRequest {
    pub position_id: String,
    pub order_id: String,
    pub role: Option<OrderRole>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PositionOrder {
    pub role: OrderRole,
    pub order: OrderSummary,
    /// Whole strategy units confirmed filled. None when the fills are unclear.
    pub filled_units: Option<u32>,
    /// Cash of the confirmed fills: positive was paid, negative was received.
    /// None without a fill or when a fill price is missing.
    pub net_debit_cents: Option<MoneyCents>,
    /// The last recorded execution.
    pub filled_at: Option<UnixMillis>,
    /// One per ticket leg, in the ticket's order.
    #[serde(default)]
    pub leg_prices: Vec<LegPrice>,
    /// Closes what the position still holds of this order's opening legs, in
    /// contracts. Closing fills count against the oldest order first.
    #[serde(default)]
    pub closing_legs: Vec<OrderLeg>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct LegPrice {
    pub price: Option<Price>,
    /// The leg's mark when the order was reviewed, not an execution.
    pub estimated: bool,
}

/// A position's result so far. An unknown amount is None, never zero.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PositionSummary {
    /// The shape and size of the filled opening and adjustment orders.
    pub strategy_type: Option<StrategyType>,
    pub units: Option<u32>,
    /// Cash of those orders: positive was paid, negative was received.
    pub entry_debit_cents: Option<MoneyCents>,
    /// Cash of the filled closing orders: positive was received.
    pub exit_credit_cents: Option<MoneyCents>,
    /// The held contracts at their marks. Positive could be sold.
    pub value_cents: Option<MoneyCents>,
    /// Final once the position is closed. Before that it includes the value of
    /// the held contracts, and is unknown while one has expired unsettled.
    pub profit_loss_cents: Option<MoneyCents>,
    /// Of the entry cash.
    pub profit_loss_percent: Option<f64>,
    /// Of the entry orders at expiration. None when they expire on different dates.
    pub max_profit: Option<PayoffBound>,
    pub max_loss: Option<PayoffBound>,
    /// Share-equivalent dollars per point, and dollars per day, of the held contracts.
    pub delta: Option<f64>,
    pub theta: Option<f64>,
    pub opened_at: Option<UnixMillis>,
    /// Set once the position is closed.
    pub closed_at: Option<UnixMillis>,
    /// Calendar days in ET from the first fill until the close, or until now.
    pub days_in_trade: Option<u32>,
    /// Until the held contracts' nearest expiration.
    pub days_to_expiration: Option<u32>,
    /// The oldest mark behind `value_cents`.
    pub marked_at: Option<UnixMillis>,
    /// The least current feed behind `value_cents`.
    pub mark_feed: Option<FeedStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PositionContract {
    pub symbol: String,
    /// Positive for long and negative for short.
    pub quantity: i64,
    pub contract: Option<OptionContract>,
    pub expired: bool,
    pub closing_leg: Option<OrderLeg>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct TrackedPosition {
    pub position_id: String,
    pub strategy_id: Option<String>,
    pub name: String,
    pub symbol: String,
    pub mode: TradeMode,
    pub created_at: UnixMillis,
    pub state: PositionState,
    /// Remaining contracts from recorded executions, if known.
    pub contracts: Option<Vec<PositionContract>>,
    pub orders: Vec<PositionOrder>,
    /// The legs of each order that closes the position, in contracts. One order
    /// when four legs are enough. Each contract is in one of them only.
    #[serde(default)]
    pub closing_orders: Vec<Vec<OrderLeg>>,
    /// Marks are read only when positions are listed.
    #[serde(default)]
    pub summary: PositionSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PositionPriceHistoryRequest {
    pub position_id: String,
    /// Exclusive UTC capture time from the preceding page.
    pub before: Option<UnixMillis>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PositionPriceHistoryResponse {
    pub samples: Vec<PositionPriceSample>,
    pub next_before: Option<UnixMillis>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PositionPriceSample {
    pub captured_at: UnixMillis,
    pub run_id: String,
    pub legs: Vec<PositionLegPrice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PositionLegPrice {
    pub symbol: String,
    /// Positive for long and negative for short.
    pub quantity: i64,
    pub bid: Option<crate::Price>,
    pub ask: Option<crate::Price>,
    pub last: Option<crate::Price>,
    pub mark: Option<crate::Price>,
    pub quote_at: Option<UnixMillis>,
    pub feed: crate::FeedStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ImportOrdersRequest {
    /// Inclusive ET calendar dates in YYYY-MM-DD. Omit the end for today.
    pub from: String,
    pub to: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ImportOrdersResponse {
    pub orders: Vec<OrderSummary>,
    pub skipped: u32,
    pub truncated: bool,
}
