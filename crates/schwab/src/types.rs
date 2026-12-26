use std::{collections::BTreeMap, time::Duration};

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, thiserror::Error)]
pub enum Error {
    #[error("Schwab authorization required")]
    AuthorizationRequired,
    #[error("Schwab credential store: {0}")]
    Store(&'static str),
    #[error("invalid Schwab input: {0}")]
    InvalidInput(&'static str),
    #[error("malformed Schwab response: {0}")]
    Malformed(&'static str),
    #[error("Schwab transport failed")]
    Transport,
    #[error("Schwab request timed out")]
    Timeout,
    #[error("Schwab rate budget exhausted")]
    RateLimited,
    #[error("Schwab token endpoint rejected the refresh")]
    RefreshRejected,
    #[error("Schwab HTTP status {status}")]
    Http {
        status: u16,
        retry_after: Option<Duration>,
    },
    #[error("Schwab streamer rejected a command (code {0})")]
    StreamCode(i64),
    #[error("Schwab stream subscription limit reached")]
    StreamCapacity,
    #[error("Schwab stream owner closed")]
    StreamClosed,
}

impl Error {
    /// Names the kind of failure without any of its text, for telemetry.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::AuthorizationRequired => "authorization_required",
            Self::Store(_) => "store",
            Self::InvalidInput(_) => "invalid_input",
            Self::Malformed(_) => "malformed",
            Self::Transport => "transport",
            Self::Timeout => "timeout",
            Self::RateLimited => "rate_limited",
            Self::RefreshRejected => "refresh_rejected",
            Self::Http { .. } => "http",
            Self::StreamCode(_) => "stream_code",
            Self::StreamCapacity => "stream_capacity",
            Self::StreamClosed => "stream_closed",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountNumber {
    pub account_number: String,
    pub hash_value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub securities_account: SecuritiesAccount,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecuritiesAccount {
    pub account_number: String,
    #[serde(rename = "type")]
    pub account_type: Option<String>,
    pub positions: Option<Vec<Position>>,
    pub current_balances: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Position {
    pub instrument: Instrument,
    pub long_quantity: Option<f64>,
    pub short_quantity: Option<f64>,
    pub average_price: Option<f64>,
    pub market_value: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Instrument {
    pub symbol: Option<String>,
    pub asset_type: Option<String>,
    pub description: Option<String>,
    pub put_call: Option<String>,
    pub underlying_symbol: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct QuoteQuery<'a> {
    pub symbols: &'a [&'a str],
    pub fields: &'a [&'a str],
    pub indicative: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quote {
    pub symbol: Option<String>,
    pub realtime: Option<bool>,
    pub quote: Option<QuotePrices>,
    pub reference: Option<QuoteReference>,
}

impl Quote {
    pub fn timestamp_ms(&self) -> Option<i64> {
        let prices = self.quote.as_ref()?;
        prices.quote_time.or_else(|| {
            self.symbol
                .as_deref()
                .filter(|symbol| symbol.starts_with('$'))?;
            prices.trade_time
        })
    }

    pub fn strike(&self) -> Option<f64> {
        self.reference
            .as_ref()
            .and_then(|reference| reference.strike_price)
            .or_else(|| {
                self.symbol.as_deref().and_then(|symbol| {
                    let (_, suffix) = option_wire_parts(symbol)?;
                    Some(suffix[7..].parse::<u32>().ok()? as f64 / 1_000.0)
                })
            })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotePrices {
    pub bid_price: Option<f64>,
    pub ask_price: Option<f64>,
    pub last_price: Option<f64>,
    pub mark: Option<f64>,
    pub bid_size: Option<i64>,
    pub ask_size: Option<i64>,
    pub total_volume: Option<i64>,
    pub open_interest: Option<i64>,
    pub quote_time: Option<i64>,
    pub trade_time: Option<i64>,
    pub volatility: Option<f64>,
    pub delta: Option<f64>,
    pub gamma: Option<f64>,
    pub theta: Option<f64>,
    pub vega: Option<f64>,
    pub rho: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuoteReference {
    pub multiplier: Option<f64>,
    pub exercise_type: Option<String>,
    pub strike_price: Option<f64>,
    pub underlying: Option<String>,
}

/// Splits broker wire text for metadata lookup. The core owns OSI construction
/// and domain validation.
pub(crate) fn option_wire_parts(symbol: &str) -> Option<(&str, &str)> {
    if !symbol.is_ascii() || !(16..=21).contains(&symbol.len()) {
        return None;
    }
    let (root, suffix) = symbol.split_at(symbol.len() - 15);
    let root = root.trim_end();
    if root.is_empty()
        || !root.bytes().all(|byte| byte.is_ascii_alphanumeric())
        || !suffix[..6].bytes().all(|byte| byte.is_ascii_digit())
        || !matches!(suffix.as_bytes()[6], b'C' | b'P')
        || !suffix[7..].bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    Some((root, suffix))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Expiration {
    pub expiration_date: NaiveDate,
    pub days_to_expiration: Option<i32>,
    pub expiration_type: Option<String>,
    #[serde(alias = "isStandard")]
    pub standard: Option<bool>,
    /// Schwab sends comma-separated roots, and may supply an array.
    #[serde(default, deserialize_with = "expiration_roots")]
    pub option_roots: Vec<String>,
    pub settlement_type: Option<String>,
}

fn expiration_roots<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Roots {
        Single(String),
        Multiple(Vec<String>),
    }
    Ok(match Option::<Roots>::deserialize(deserializer)? {
        Some(Roots::Single(roots)) => roots
            .split(',')
            .map(str::trim)
            .filter(|root| !root.is_empty())
            .map(str::to_owned)
            .collect(),
        Some(Roots::Multiple(roots)) => roots,
        None => Vec::new(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum OptionSide {
    Call,
    Put,
}

impl OptionSide {
    pub(crate) fn broker(self) -> &'static str {
        match self {
            Self::Call => "CALL",
            Self::Put => "PUT",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChainQuery<'a> {
    pub symbol: &'a str,
    pub from_date: NaiveDate,
    pub to_date: NaiveDate,
    pub side: Option<OptionSide>,
    pub strike_count: Option<u32>,
    /// Filters broker contracts after validation. A missing filter retains every root.
    pub root: Option<&'a str>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionChain {
    pub symbol: String,
    pub underlying_price: Option<f64>,
    pub contracts: Vec<OptionContract>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionContract {
    pub symbol: String,
    pub root: String,
    pub side: OptionSide,
    pub strike: f64,
    pub expiration_date: NaiveDate,
    pub settlement_type: Option<String>,
    pub exercise_type: Option<String>,
    pub multiplier: Option<f64>,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub last: Option<f64>,
    pub mark: Option<f64>,
    /// Annualized implied volatility as a fraction, e.g. 0.185 for 18.5%.
    pub volatility: Option<f64>,
    pub delta: Option<f64>,
    pub gamma: Option<f64>,
    pub theta: Option<f64>,
    pub vega: Option<f64>,
    pub rho: Option<f64>,
    pub open_interest: Option<i64>,
    pub total_volume: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketHours {
    pub is_open: bool,
    pub session_hours: Option<Sessions>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sessions {
    pub regular_market: Option<Vec<MarketSession>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketSession {
    pub start: DateTime<chrono::FixedOffset>,
    pub end: DateTime<chrono::FixedOffset>,
}

pub type Markets = BTreeMap<String, BTreeMap<String, MarketHours>>;

#[derive(Debug, Clone)]
pub struct OrderQuery<'a> {
    pub from_entered_time: DateTime<Utc>,
    pub to_entered_time: DateTime<Utc>,
    pub max_results: Option<u32>,
    pub status: Option<&'a str>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderRequest {
    pub duration: OrderDuration,
    pub order_type: OrderType,
    pub complex_order_strategy_type: ComplexStrategy,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_price: Option<f64>,
    pub order_leg_collection: Vec<OrderLeg>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OrderDuration {
    Day,
    GoodTillCancel,
}

impl OrderDuration {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Day => "DAY",
            Self::GoodTillCancel => "GOOD_TILL_CANCEL",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OrderType {
    Limit,
    Market,
    Stop,
    NetDebit,
    NetCredit,
    NetZero,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ComplexStrategy {
    None,
    Vertical,
    BackRatio,
    CollarSynthetic,
    VerticalRoll,
    UnbalancedVerticalRoll,
    Calendar,
    Diagonal,
    Straddle,
    Strangle,
    DoubleDiagonal,
    IronCondor,
    UnbalancedIronCondor,
    Butterfly,
    UnbalancedButterfly,
    Condor,
    UnbalancedCondor,
    Custom,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderLeg {
    pub quantity: u32,
    pub instruction: Instruction,
    pub instrument: OrderInstrument,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Instruction {
    Buy,
    Sell,
    BuyToOpen,
    SellToOpen,
    BuyToClose,
    SellToClose,
}

impl Instruction {
    pub(crate) fn buys(self) -> bool {
        matches!(self, Self::Buy | Self::BuyToOpen | Self::BuyToClose)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderInstrument {
    pub symbol: String,
    pub asset_type: AssetType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AssetType {
    Equity,
    Option,
}

#[derive(Debug)]
pub enum PlaceOutcome {
    Accepted {
        id: i64,
    },
    Rejected {
        status: u16,
        message: Option<String>,
    },
    Unknown,
}

#[derive(Debug)]
pub enum CancelOutcome {
    Acknowledged {
        order: Option<Box<Order>>,
    },
    Rejected {
        status: u16,
        message: Option<String>,
    },
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderState {
    Terminal,
    Live,
    Pending,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Order {
    pub order_id: i64,
    pub status: String,
    pub status_description: Option<String>,
    #[serde(default, deserialize_with = "order_time")]
    pub entered_time: Option<DateTime<chrono::FixedOffset>>,
    #[serde(default, deserialize_with = "order_time")]
    pub close_time: Option<DateTime<chrono::FixedOffset>>,
    pub price: Option<f64>,
    pub stop_price: Option<f64>,
    pub quantity: Option<f64>,
    pub filled_quantity: Option<f64>,
    pub remaining_quantity: Option<f64>,
    pub order_type: Option<String>,
    pub duration: Option<String>,
    pub complex_order_strategy_type: Option<String>,
    pub order_leg_collection: Option<Vec<BrokerOrderLeg>>,
    pub order_activity_collection: Option<Vec<OrderActivity>>,
    pub child_order_strategies: Option<Vec<Order>>,
}

impl Order {
    pub fn state(&self) -> OrderState {
        match self.status.as_str() {
            "FILLED" | "CANCELED" | "CANCELLED" | "REJECTED" | "EXPIRED" | "REPLACED" => {
                OrderState::Terminal
            }
            "WORKING" | "QUEUED" | "ACCEPTED" | "NEW" | "AWAITING_RELEASE_TIME" => OrderState::Live,
            "PENDING_ACTIVATION"
            | "PENDING_CANCEL"
            | "PENDING_REPLACE"
            | "AWAITING_PARENT_ORDER"
            | "AWAITING_CONDITION"
            | "AWAITING_STOP_CONDITION"
            | "AWAITING_MANUAL_REVIEW"
            | "AWAITING_UR_OUT" => OrderState::Pending,
            _ => OrderState::Unknown,
        }
    }
}

fn order_time<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<DateTime<chrono::FixedOffset>>, D::Error> {
    let Some(text) = Option::<String>::deserialize(deserializer)? else {
        return Ok(None);
    };
    let parsed = DateTime::parse_from_rfc3339(&text)
        .or_else(|_| DateTime::parse_from_str(&text, "%Y-%m-%dT%H:%M:%S%.f%z"));
    parsed.map(Some).map_err(serde::de::Error::custom)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokerOrderLeg {
    pub leg_id: Option<i64>,
    pub instrument: Option<Instrument>,
    pub instruction: Option<String>,
    pub quantity: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderActivity {
    pub execution_type: Option<String>,
    pub activity_id: Option<Value>,
    pub quantity: Option<f64>,
    pub execution_legs: Option<Vec<ExecutionLeg>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionLeg {
    pub leg_id: Option<i64>,
    pub quantity: Option<f64>,
    pub price: Option<f64>,
    #[serde(default, deserialize_with = "order_time")]
    pub time: Option<DateTime<chrono::FixedOffset>>,
}
