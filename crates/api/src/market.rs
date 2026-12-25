use crate::{Price, UnixMillis};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ExpirationsRequest {
    pub symbol: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ExpirationsResponse {
    pub symbol: String,
    pub expirations: Vec<Expiration>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Expiration {
    pub key: ExpirationKey,
    pub settlement_at: Option<UnixMillis>,
    pub days_to_expiration: Option<u32>,
}

/// The root and settlement distinguish expirations on the same market date.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ExpirationKey {
    /// ET market date in YYYY-MM-DD.
    pub date: String,
    pub root: String,
    pub settlement: Settlement,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum Settlement {
    Am,
    Pm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum OptionRight {
    Call,
    Put,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct OptionContract {
    /// Padded OSI symbol.
    pub symbol: String,
    pub expiration: Expiration,
    pub strike: Price,
    pub right: OptionRight,
    pub multiplier: Option<u32>,
    pub price_tick: Option<Price>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct OptionChainRequest {
    pub symbol: String,
    #[serde(flatten)]
    pub expiration: ExpirationKey,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct OptionChainResponse {
    pub symbol: String,
    pub expiration: Expiration,
    pub captured_at: UnixMillis,
    pub underlying_quote: Option<Quote>,
    pub contracts: Vec<ChainContract>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ChainContract {
    pub contract: OptionContract,
    pub quote: Option<Quote>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct QuotesRequest {
    /// Comma-separated underlying and/or option symbols in a GET query.
    pub symbols: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct QuotesResponse {
    pub captured_at: UnixMillis,
    pub quotes: Vec<Quote>,
    pub unavailable_symbols: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Quote {
    pub symbol: String,
    pub bid: Option<Price>,
    pub ask: Option<Price>,
    pub last: Option<Price>,
    pub mark: Option<Price>,
    /// Spot for display and strike snapping: last, else mark, else midpoint.
    #[serde(default)]
    pub price: Option<Price>,
    pub change: Option<Price>,
    /// Percentage points, e.g. 0.13 represents 0.13%.
    pub change_percent: Option<f64>,
    /// Volatility as a fraction, e.g. 0.113 represents 11.3%.
    pub implied_volatility: Option<f64>,
    pub delta: Option<f64>,
    pub theta: Option<f64>,
    #[serde(default)]
    pub gamma: Option<f64>,
    #[serde(default)]
    pub vega: Option<f64>,
    #[serde(default)]
    pub rho: Option<f64>,
    #[serde(default)]
    pub volume: Option<u64>,
    #[serde(default)]
    pub open_interest: Option<u64>,
    pub quote_at: Option<UnixMillis>,
    pub feed: FeedStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum FeedStatus {
    Live,
    Delayed,
    Stale,
    Offline,
    Unknown,
}
