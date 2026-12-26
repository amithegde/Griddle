//! Several orders reviewed and sent as one trade.

use crate::{
    MoneyCents, OrderPreviewResponse, OrderSummary, OrderTicket, PayoffBound, PositionDraft,
    TableSize, TradeMode, UnixMillis,
};
use serde::{Deserialize, Serialize};

/// The most orders in one batch.
pub const MAX_BATCH_ORDERS: usize = 8;

/// Values the payoff of all `drafts` together, at the cash of their limits or
/// else of their marks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct AnalyzeBatchRequest {
    pub symbol: String,
    pub drafts: Vec<PositionDraft>,
    pub iv_multiplier: Option<f64>,
    /// Valuation this far from now (0) to the front expiry (100).
    pub date_percent: Option<f64>,
    /// Chart this many percent either side of spot.
    pub range_percent: Option<f64>,
    pub table: Option<TableSize>,
}

/// One to eight orders on one underlying, all for one position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct BatchPreviewRequest {
    /// In the order they are to be sent.
    pub tickets: Vec<OrderTicket>,
    #[serde(default)]
    pub mode: TradeMode,
    pub strategy_id: Option<String>,
    /// Submitting creates a position when this is omitted.
    pub position_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct BatchPreviewResponse {
    pub batch_id: String,
    pub created_at: UnixMillis,
    pub expires_at: UnixMillis,
    /// When a review of this batch must be abandoned; at most `expiresAt`.
    pub review_expires_at: UnixMillis,
    /// Each order on its own, in the order they will be sent.
    pub orders: Vec<OrderPreviewResponse>,
    /// All orders together. Positive is a debit, negative is a credit.
    pub net_debit_cents: Option<MoneyCents>,
    pub max_profit: Option<PayoffBound>,
    pub max_loss: Option<PayoffBound>,
    pub estimated: bool,
    /// Cautions about the orders together. Each order also has its own.
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SubmitBatchRequest {
    pub batch_id: String,
    pub idempotency_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SubmitBatchResponse {
    pub position_id: String,
    /// One for each order of the batch, in the order they were to be sent.
    pub orders: Vec<BatchOrder>,
}

/// What became of one order of a batch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BatchOrder {
    /// Booked, and in Live sent. Its state tells whether Schwab accepted it.
    Sent { order: Box<OrderSummary> },
    /// Never sent, and it will not be.
    Unsent { reason: String },
}
