use crate::{MoneyCents, OrderLeg, OrderLimit, Price, PriceEffect, UnixMillis};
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
    /// Also value a date by price table over the chart range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional = nullable))]
    pub table: Option<TableSize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct TableSize {
    /// Odd, 5 to 41, so that the middle row is the current spot.
    pub rows: u32,
    /// The most dates to return, 2 to 16.
    pub columns: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SpotRange {
    pub low: Price,
    pub high: Price,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct AnalyzeResponse {
    pub as_of: Option<UnixMillis>,
    pub front_expiry_at: Option<UnixMillis>,
    /// Positive is a debit, negative is a credit.
    pub net_debit_cents: Option<MoneyCents>,
    pub max_profit: Option<PayoffBound>,
    pub max_loss: Option<PayoffBound>,
    /// At the front expiry. An empty list means the known curve has none.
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
    /// Cash for the whole order at the live executable side. Positive is a debit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional = nullable))]
    pub natural_debit_cents: Option<MoneyCents>,
    /// Cash and direction constraints for a limit on these legs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional = nullable))]
    pub limit_pricing: Option<LimitPricing>,
    /// Request limit minus package mid, signed with debit positive.
    #[serde(default)]
    pub limit_vs_mid: Option<Price>,
    /// Risk-neutral probability, 0 to 1, of a profit at the front expiry.
    #[serde(default)]
    pub chance_of_profit: Option<f64>,
    /// Position totals now, after the IV multiplier.
    #[serde(default)]
    pub greeks: Option<PositionGreeks>,
    /// Half-width of the chart and table around spot, requested or fitted.
    #[serde(default)]
    pub range_percent: Option<f64>,
    #[serde(default)]
    pub table: Option<PayoffTable>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct LimitPricing {
    /// Dollars per premium point per reduced spread, if the same for every leg.
    pub cash_multiplier: Option<u32>,
    /// Effects compatible with the actual buy and sell instructions.
    pub effects: Vec<PriceEffect>,
    /// A direction determined from the legs alone, if there is one.
    #[serde(default)]
    pub direction_without_quotes: Option<PriceEffect>,
}

/// Dollars for the whole position, modeled at the current spot and time.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PositionGreeks {
    /// Per point of the underlying.
    pub delta: f64,
    /// Change in delta per point.
    pub gamma: f64,
    /// Per calendar day.
    pub theta: f64,
    /// Per volatility point.
    pub vega: f64,
    /// Per percentage point of the interest rate.
    pub rho: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PayoffTable {
    /// Valuation instants, ascending, from now to the front expiry.
    pub dates: Vec<UnixMillis>,
    /// Highest spot first.
    pub rows: Vec<PayoffTableRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PayoffTableRow {
    pub spot: Price,
    /// One per date.
    pub profit_loss_cents: Vec<Option<MoneyCents>>,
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
    /// Where the curve crosses zero, None when it is unknown. A curve before
    /// the front expiry gives only the crossings within its points.
    #[serde(default)]
    pub breakevens: Option<Vec<Breakeven>>,
    pub points: Vec<CurvePoint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum CurveKind {
    Current,
    Projected,
    /// Between the projected date and the front expiry.
    Later,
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
