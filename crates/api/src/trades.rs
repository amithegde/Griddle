use serde::{Deserialize, Serialize};

use crate::{OptionContract, OrderLeg, OrderSummary, UnixMillis};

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
