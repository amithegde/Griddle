use crate::model::{DAYS_PER_YEAR, d_values, normal_pdf};
use crate::{Valuation, normal_cdf};

/// European Black–Scholes–Merton sensitivities per underlying unit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Greeks {
    /// Per point of spot.
    pub delta: f64,
    /// Change in delta per point.
    pub gamma: f64,
    /// Per calendar day.
    pub theta: f64,
    /// Per volatility point, 0.01 of IV.
    pub vega: f64,
    /// Per percentage point of the risk-free rate.
    pub rho: f64,
}

/// Returns None for invalid inputs, which include a spot that is not positive.
/// With no time or no volatility left, delta is the slope of the intrinsic
/// value and the other sensitivities are zero.
pub fn greeks(valuation: Valuation, volatility: f64) -> Option<Greeks> {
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
        || spot <= 0.0
        || strike <= 0.0
        || years < 0.0
        || volatility < 0.0
    {
        return None;
    }
    let sign = side.sign();
    let carry = (-rates.dividend * years).exp();
    let discounted_spot = spot * carry;
    let discounted_strike = strike * (-rates.risk_free * years).exp();
    let deviation = volatility * years.sqrt();
    let output = if deviation == 0.0 {
        let in_the_money = sign * (discounted_spot - discounted_strike) > 0.0;
        Greeks {
            delta: if in_the_money { sign * carry } else { 0.0 },
            ..Greeks::default()
        }
    } else {
        let drift = (rates.risk_free - rates.dividend) * years;
        let (d1, d2) = d_values(spot, strike, drift, deviation);
        let density = discounted_spot * normal_pdf(d1);
        let spot_leg = discounted_spot * normal_cdf(sign * d1);
        let strike_leg = discounted_strike * normal_cdf(sign * d2);
        let yearly = -density * volatility / (2.0 * years.sqrt())
            + sign * (rates.dividend * spot_leg - rates.risk_free * strike_leg);
        Greeks {
            delta: sign * carry * normal_cdf(sign * d1),
            gamma: density / (spot * spot * deviation),
            theta: yearly / DAYS_PER_YEAR,
            vega: density * years.sqrt() / 100.0,
            rho: sign * years * strike_leg / 100.0,
        }
    };
    [
        output.delta,
        output.gamma,
        output.theta,
        output.vega,
        output.rho,
    ]
    .into_iter()
    .all(f64::is_finite)
    .then_some(output)
}
