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

/// Resolves sticky-strike IVs in leg order. Only live legs contribute to the
/// peer mean. Expired legs can retain a quote as metadata.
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
            let iv = leg
                .quoted_iv
                .filter(|iv| iv.is_finite() && *iv > 0.0)
                .map(|value| Volatility {
                    value,
                    source: VolatilitySource::Quoted,
                })
                .or_else(|| {
                    let value =
                        implied_volatility(leg.valuation(spot, as_of_ms, rates), leg.mark?)?;
                    Some(Volatility {
                        value,
                        source: VolatilitySource::Solved,
                    })
                });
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
}

/// Unsigned option values in ticks, with unpriceable points represented by None.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LegValues {
    pub current: Option<i64>,
    pub projected: Option<i64>,
    pub front_expiry: Option<i64>,
}

/// Values one leg at each sampled spot, in input order. The IV multiplier
/// must be between 0.5 and 2.0, inclusive. Intrinsic values require no IV.
pub fn leg_values(
    leg: OptionLeg,
    spots: &[i64],
    dates: CurveDates,
    rates: Rates,
    iv: Option<Volatility>,
    iv_multiplier: f64,
) -> Vec<LegValues> {
    let scaled_iv = iv
        .filter(|iv| iv.value.is_finite() && iv.value > 0.0)
        .filter(|_| (0.5..=2.0).contains(&iv_multiplier))
        .map(|iv| iv.value * iv_multiplier)
        .filter(|iv| *iv > 0.0);
    let price = |spot: i64, valuation_ms: i64| {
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
        black_scholes(leg.valuation(spot, valuation_ms, rates), scaled_iv?)
    };
    spots
        .iter()
        .map(|&spot| LegValues {
            current: price(spot, dates.as_of_ms),
            projected: price(spot, dates.projected_ms),
            front_expiry: price(spot, dates.front_ms),
        })
        .collect()
}
