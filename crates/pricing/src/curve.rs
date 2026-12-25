use crate::model::points;
use crate::{Rates, Side, Valuation, black_scholes, implied_volatility, years_to_expiry};

/// Unsigned contract inputs. Strike is in ticks and mark is in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OptionLeg {
    pub side: Side,
    pub strike: i64,
    pub settlement_ms: i64,
    pub quoted_iv: Option<f64>,
    pub mark: Option<f64>,
    /// The mark was quoted against a later or earlier spot than the one given.
    pub mark_off_spot: bool,
    pub american: bool,
}

impl OptionLeg {
    /// A live American valuation uses the European approximation in v1.
    pub fn is_estimated_at(self, valuation_ms: i64) -> bool {
        self.american && valuation_ms < self.settlement_ms
    }

    fn valuation(self, spot: i64, valuation_ms: i64, rates: Rates) -> Valuation {
        Valuation {
            side: self.side,
            spot: points(spot),
            strike: points(self.strike),
            years: years_to_expiry(valuation_ms, self.settlement_ms),
            rates,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolatilitySource {
    Quoted,
    Solved,
    Peer,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volatility {
    pub value: f64,
    pub source: VolatilitySource,
}

/// Resolves sticky-strike IVs in leg order. A mark comes before the quoted IV,
/// which is another model's and would not give the mark back, unless spot has
/// moved since: that move would pass for volatility. Only live legs contribute
/// to the peer mean. Expired legs can retain a quote as metadata.
pub fn select_volatilities(
    legs: &[OptionLeg],
    spot: i64,
    as_of_ms: i64,
    rates: Rates,
) -> Vec<Option<Volatility>> {
    let mut peer_mean = 0.0;
    let mut peer_count = 0.0;
    let mut selected: Vec<_> = legs
        .iter()
        .map(|leg| {
            let live = leg.settlement_ms > as_of_ms;
            let solved = live
                .then_some(leg.mark)
                .flatten()
                .and_then(|mark| implied_volatility(leg.valuation(spot, as_of_ms, rates), mark))
                .map(|value| Volatility {
                    value,
                    source: VolatilitySource::Solved,
                });
            let quoted = leg
                .quoted_iv
                .filter(|iv| iv.is_finite() && *iv > 0.0)
                .map(|value| Volatility {
                    value,
                    source: VolatilitySource::Quoted,
                });
            let iv = if leg.mark_off_spot {
                quoted.or(solved)
            } else {
                solved.or(quoted)
            };
            if let Some(iv) = iv
                && live
            {
                peer_count += 1.0;
                peer_mean += (iv.value - peer_mean) / peer_count;
            }
            iv
        })
        .collect();
    if peer_count > 0.0 {
        for (leg, iv) in legs.iter().zip(&mut selected) {
            if iv.is_none() && leg.settlement_ms > as_of_ms {
                *iv = Some(Volatility {
                    value: peer_mean,
                    source: VolatilitySource::Peer,
                });
            }
        }
    }
    selected
}

/// Three ordered UTC instants in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CurveDates {
    as_of_ms: i64,
    projected_ms: i64,
    front_ms: i64,
}

impl CurveDates {
    pub fn new(as_of_ms: i64, front_ms: i64, projected_ms: Option<i64>) -> Option<Self> {
        if front_ms < as_of_ms {
            return None;
        }
        let midpoint = as_of_ms.midpoint(front_ms);
        Some(Self {
            as_of_ms,
            projected_ms: projected_ms.unwrap_or(midpoint).clamp(as_of_ms, front_ms),
            front_ms,
        })
    }

    pub fn projected_ms(self) -> i64 {
        self.projected_ms
    }

    /// Three quarters of the way from the projected date to the front expiry,
    /// where about half of the time value left at the projected date remains:
    /// time value falls with the square root of the time to expiry.
    pub fn later_ms(self) -> i64 {
        self.projected_ms + (self.front_ms - self.projected_ms) / 4 * 3
    }
}

/// Unsigned option values in ticks, with unpriceable points represented by None.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LegValues {
    pub current: Option<i64>,
    pub projected: Option<i64>,
    pub later: Option<i64>,
    pub front_expiry: Option<i64>,
}

/// The IV multipliers a valuation accepts.
pub const IV_MULTIPLIERS: std::ops::RangeInclusive<f64> = 0.1..=3.0;

/// The unsigned value of one leg in ticks, or None when it is unpriceable.
/// The IV multiplier must be in [`IV_MULTIPLIERS`]. Intrinsic values require
/// no IV.
pub fn leg_value(
    leg: OptionLeg,
    spot: i64,
    valuation_ms: i64,
    rates: Rates,
    iv: Option<Volatility>,
    iv_multiplier: f64,
) -> Option<i64> {
    if leg.strike <= 0 || spot < 0 {
        return None;
    }
    if valuation_ms >= leg.settlement_ms {
        let intrinsic = match leg.side {
            Side::Call => spot - leg.strike,
            Side::Put => leg.strike - spot,
        };
        return Some(intrinsic.max(0));
    }
    let iv = scaled_volatility(iv, iv_multiplier)?;
    black_scholes(leg.valuation(spot, valuation_ms, rates), iv)
}

/// A usable IV after the multiplier.
pub fn scaled_volatility(iv: Option<Volatility>, iv_multiplier: f64) -> Option<f64> {
    iv.filter(|iv| iv.value.is_finite() && iv.value > 0.0)
        .filter(|_| IV_MULTIPLIERS.contains(&iv_multiplier))
        .map(|iv| iv.value * iv_multiplier)
        .filter(|iv| *iv > 0.0)
}

/// Values one leg at each sampled spot, in input order, as [`leg_value`] does.
pub fn leg_values(
    leg: OptionLeg,
    spots: &[i64],
    dates: CurveDates,
    rates: Rates,
    iv: Option<Volatility>,
    iv_multiplier: f64,
) -> Vec<LegValues> {
    let price = |spot, valuation_ms| leg_value(leg, spot, valuation_ms, rates, iv, iv_multiplier);
    spots
        .iter()
        .map(|&spot| LegValues {
            current: price(spot, dates.as_of_ms),
            projected: price(spot, dates.projected_ms),
            later: price(spot, dates.later_ms()),
            front_expiry: price(spot, dates.front_ms),
        })
        .collect()
}
