use std::f64::consts::FRAC_1_SQRT_2;

pub const POINT_SCALE: i64 = 10_000;
pub(crate) const DAYS_PER_YEAR: f64 = 365.2422;
const MILLIS_PER_DAY: f64 = 86_400_000.0;
const IV_MIN: f64 = 0.0001;
const IV_MAX: f64 = 5.0;
const PRICE_TOLERANCE: f64 = 1e-6;
const IV_TOLERANCE: f64 = 1e-13;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Call,
    Put,
}

impl Side {
    fn sign(self) -> f64 {
        match self {
            Self::Call => 1.0,
            Self::Put => -1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rates {
    pub risk_free: f64,
    pub dividend: f64,
}

impl Rates {
    pub(crate) fn is_finite(self) -> bool {
        self.risk_free.is_finite() && self.dividend.is_finite()
    }
}

/// Prices and strikes in points, horizon in years, rates and IV as fractions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Valuation {
    pub side: Side,
    pub spot: f64,
    pub strike: f64,
    pub years: f64,
    pub rates: Rates,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParityPair {
    pub strike: f64,
    pub call_mid: f64,
    pub put_mid: f64,
}

/// Converts points to ticks of 1/10,000 point, rounding ties away from zero.
pub fn quantize(points: f64) -> Option<i64> {
    let ticks = (points * POINT_SCALE as f64).round();
    // i64::MAX rounds up to 2^63 in f64. The upper bound is exclusive.
    (ticks >= i64::MIN as f64 && ticks < -(i64::MIN as f64)).then_some(ticks as i64)
}

pub(crate) fn points(ticks: i64) -> f64 {
    ticks as f64 / POINT_SCALE as f64
}

/// Actual elapsed milliseconds divided by the mean Gregorian year.
pub fn years_to_expiry(valuation_ms: i64, settlement_ms: i64) -> f64 {
    let elapsed = (i128::from(settlement_ms) - i128::from(valuation_ms)).max(0);
    elapsed as f64 / (DAYS_PER_YEAR * MILLIS_PER_DAY)
}

/// Standard normal CDF. Complementary error function preserves the lower tail.
pub fn normal_cdf(x: f64) -> f64 {
    0.5 * libm::erfc(-x * FRAC_1_SQRT_2)
}

/// Quantized European value in ticks per underlying unit.
pub fn black_scholes(valuation: Valuation, volatility: f64) -> Option<i64> {
    quantize(raw_price(valuation, volatility)?)
}

pub(crate) fn raw_price(valuation: Valuation, volatility: f64) -> Option<f64> {
    let Valuation {
        side,
        spot,
        strike,
        years,
        rates,
    } = valuation;
    if ![spot, strike, years, volatility]
        .into_iter()
        .all(f64::is_finite)
        || !rates.is_finite()
        || spot < 0.0
        || strike <= 0.0
        || years < 0.0
        || volatility < 0.0
    {
        return None;
    }

    let sign = side.sign();
    if years == 0.0 {
        return Some((sign * (spot - strike)).max(0.0));
    }
    let risk_exponent = -rates.risk_free * years;
    let discounted_strike = strike * risk_exponent.exp();
    if spot == 0.0 {
        return match side {
            Side::Call => Some(0.0),
            Side::Put => discounted_strike.is_finite().then_some(discounted_strike),
        };
    }
    let dividend_exponent = -rates.dividend * years;
    let discounted_spot = spot * dividend_exponent.exp();
    let deviation = volatility * years.sqrt();
    if ![discounted_strike, discounted_spot, deviation]
        .into_iter()
        .all(f64::is_finite)
    {
        return None;
    }
    let value = if deviation == 0.0 {
        sign * (discounted_spot - discounted_strike)
    } else {
        let difference = spot - strike;
        let log_moneyness = if difference.abs() < strike / 2.0 {
            (difference / strike).ln_1p()
        } else {
            spot.ln() - strike.ln()
        };
        let drift = dividend_exponent - risk_exponent;
        let center = (log_moneyness + drift) / deviation;
        let d1 = center + deviation / 2.0;
        let d2 = center - deviation / 2.0;
        sign * (discounted_spot * normal_cdf(sign * d1) - discounted_strike * normal_cdf(sign * d2))
    };
    value.is_finite().then_some(value.max(0.0))
}

/// Inverts an unrounded model price against a positive mark in points.
pub fn implied_volatility(valuation: Valuation, mark: f64) -> Option<f64> {
    if !mark.is_finite() || mark <= 0.0 || valuation.years <= 0.0 || valuation.spot <= 0.0 {
        return None;
    }
    let min_price = raw_price(valuation, IV_MIN)?;
    let max_price = raw_price(valuation, IV_MAX)?;
    if mark > max_price || min_price - mark > PRICE_TOLERANCE {
        return None;
    }
    if mark <= min_price {
        return Some(IV_MIN);
    }

    let (mut low, mut high) = (IV_MIN, IV_MAX);
    for _ in 0..200 {
        let mid = low.midpoint(high);
        let price = raw_price(valuation, mid)?;
        if high - low <= IV_TOLERANCE {
            return ((price - mark).abs() <= PRICE_TOLERANCE).then_some(mid);
        }
        if price < mark {
            low = mid;
        } else {
            high = mid;
        }
    }
    None
}

const MIN_PARITY_YEARS: f64 = 1.0 / DAYS_PER_YEAR;
const MIN_PARITY_RATE: f64 = -0.10;
const MAX_PARITY_RATE: f64 = 0.25;

/// Infers annualized carry from a front-expiry midpoint pair with at least one
/// calendar day remaining and an implied rate between -10% and 25%, inclusive.
pub fn carry_rate(spot: f64, years: f64, pair: ParityPair) -> Option<f64> {
    if ![spot, years, pair.strike, pair.call_mid, pair.put_mid]
        .into_iter()
        .all(f64::is_finite)
        || spot <= 0.0
        || years < MIN_PARITY_YEARS
        || pair.strike <= 0.0
        || pair.call_mid <= 0.0
        || pair.put_mid <= 0.0
    {
        return None;
    }
    let forward = pair.strike + (pair.call_mid - pair.put_mid);
    if !forward.is_finite() || forward <= 0.0 {
        return None;
    }
    let change = forward - spot;
    let log_ratio = if change.abs() < spot / 2.0 {
        (change / spot).ln_1p()
    } else {
        forward.ln() - spot.ln()
    };
    let rate = log_ratio / years;
    (MIN_PARITY_RATE..=MAX_PARITY_RATE)
        .contains(&rate)
        .then_some(rate)
}

/// Selects a shared rate. Supply only pairs at the front settlement instant,
/// ordered by preference for equal distances from spot.
pub fn select_rates(
    explicit: Option<Rates>,
    has_american_leg: bool,
    spot: f64,
    front_years: f64,
    front_pairs: &[ParityPair],
) -> Option<Rates> {
    if let Some(rates) = explicit {
        return rates.is_finite().then_some(rates);
    }
    let risk_free = if has_american_leg {
        0.05
    } else {
        front_pairs
            .iter()
            .filter_map(|&pair| {
                let rate = carry_rate(spot, front_years, pair)?;
                Some(((spot - pair.strike).abs(), rate))
            })
            .min_by(|left, right| left.0.total_cmp(&right.0))
            .map_or(0.0, |(_, rate)| rate)
    };
    Some(Rates {
        risk_free,
        dividend: 0.0,
    })
}
