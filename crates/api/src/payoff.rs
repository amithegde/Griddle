use crate::{MoneyCents, OrderLeg, OrderLimit, Price, UnixMillis};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct AnalyzeRequest {
    pub symbol: String,
    pub legs: Vec<OrderLeg>,
    pub quantity: u32,
    pub limit: Option<OrderLimit>,
    pub valuation_at: Option<UnixMillis>,
    pub iv_multiplier: Option<f64>,
    pub range: Option<SpotRange>,
    /// Valuation this far from now (0) to the front expiry (100).
    /// Not with `valuationAt`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional = nullable))]
    pub date_percent: Option<f64>,
    /// Chart this many percent either side of spot. Not with `range`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional = nullable))]
    pub range_percent: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SpotRange {
    pub low: Price,
    pub high: Price,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct AnalyzeResponse {
    pub as_of: Option<UnixMillis>,
    pub front_expiry_at: Option<UnixMillis>,
    /// Positive is a debit, negative is a credit.
    pub net_debit_cents: Option<MoneyCents>,
    pub max_profit: Option<PayoffBound>,
    pub max_loss: Option<PayoffBound>,
    /// An empty list means the known curve has no breakevens.
    pub breakevens: Option<Vec<Breakeven>>,
    pub curves: Vec<PayoffCurve>,
    pub strategy_type: Option<StrategyType>,
    /// True for modeled front-expiry risk.
    pub estimated: bool,
    /// Mean leg IV after the multiplier, in basis points (1130 = 11.3%).
    pub average_iv_bps: Option<u32>,
    /// Current package prices per reduced strategy unit; None if any leg quote is unusable.
    #[serde(default)]
    pub market: Option<PackageMarket>,
    /// Request limit minus package mid, signed with debit positive.
    #[serde(default)]
    pub limit_vs_mid: Option<Price>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PackageMarket {
    /// Crossing the market on every leg.
    pub natural: OrderLimit,
    pub mid: OrderLimit,
    /// Joining the near side on every leg.
    pub passive: OrderLimit,
    /// Lower side of the quoted package: passive for a debit, natural for a credit.
    pub bid: OrderLimit,
    /// Upper side of the quoted package.
    pub ask: OrderLimit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PayoffBound {
    Finite { cents: MoneyCents },
    Unbounded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Breakeven {
    Point {
        spot: Price,
    },
    /// A missing upper bound represents a flat zero tail.
    Interval {
        low: Price,
        high: Option<Price>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PayoffCurve {
    pub kind: CurveKind,
    pub valuation_at: UnixMillis,
    pub estimated: bool,
    pub points: Vec<CurvePoint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum CurveKind {
    Current,
    Projected,
    FrontExpiry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct CurvePoint {
    pub spot: Price,
    pub profit_loss_cents: Option<MoneyCents>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum StrategyType {
    Single,
    Vertical,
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
