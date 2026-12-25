use crate::model::{DAYS_PER_YEAR, points};
use crate::{OptionLeg, Valuation, Volatility, quantize};

/// Chooses the nearest-to-spot IV among live legs within half a day of the
/// earliest usable settlement. Equal distances preserve input leg order.
pub fn atm_volatility(
    spot: i64,
    as_of_ms: i64,
    legs: &[(OptionLeg, Option<Volatility>)],
) -> Option<f64> {
    const HALF_DAY_MS: u64 = 43_200_000;
    let usable = || {
        legs.iter().filter_map(|(leg, iv)| {
            let iv = (*iv)?.value;
            (leg.settlement_ms > as_of_ms && leg.strike > 0 && iv.is_finite() && iv > 0.0)
                .then_some((leg, iv))
        })
    };
    let earliest = usable().map(|(leg, _)| leg.settlement_ms).min()?;
    usable()
        .filter(|(leg, _)| leg.settlement_ms.abs_diff(earliest) <= HALF_DAY_MS)
        .min_by_key(|(leg, _)| leg.strike.abs_diff(spot))
        .map(|(_, iv)| iv)
}

/// Returns sorted, unique spot ticks for mixed-expiry risk sampling.
/// Supply the selected ATM IV as a fraction, or None when unavailable.
pub fn mixed_expiry_grid(
    spot: i64,
    strikes: &[i64],
    front_years: f64,
    atm_iv: Option<f64>,
) -> Option<Vec<i64>> {
    let min_strike = *strikes.iter().min()?;
    let max_strike = *strikes.iter().max()?;
    let iv = atm_iv.unwrap_or(0.0);
    if spot <= 0
        || min_strike <= 0
        || !front_years.is_finite()
        || front_years < 0.0
        || !iv.is_finite()
        || iv < 0.0
    {
        return None;
    }
    let spot = points(spot);
    let band = (4.0 * spot * iv * front_years.max(1.0 / DAYS_PER_YEAR).sqrt()).max(0.02 * spot);
    let pad = 0.25 * points(max_strike - min_strike) + 0.01 * spot;
    let lower = quantize((spot - band).min(points(min_strike) - pad).max(0.0))?;
    let upper = quantize((spot + band).max(points(max_strike) + pad))?;
    Some(sample(lower, upper, 600, strikes, 0))
}

/// Returns sorted, unique chart spot ticks. Inject strikes, breakevens and
/// transition spots through `extras`. Spot itself is always included.
pub fn chart_grid(spot: i64, half_width: f64, extras: &[i64]) -> Option<Vec<i64>> {
    if spot <= 0 || !(0.02..=0.8).contains(&half_width) {
        return None;
    }
    let lower = quantize(points(spot) * (1.0 - half_width))?;
    let upper = quantize(points(spot) * (1.0 + half_width))?;
    let mut injections = vec![spot];
    injections.extend(
        extras
            .iter()
            .copied()
            .filter(|&x| (lower..=upper).contains(&x)),
    );
    Some(sample(
        lower,
        upper,
        400,
        &injections,
        (upper - lower) / 10_000,
    ))
}

/// Samples near an option's model transition, using the adjusted live IV.
pub fn transition_spots(valuation: Valuation, adjusted_iv: f64) -> Option<Vec<i64>> {
    if !valuation.rates.is_finite()
        || !valuation.strike.is_finite()
        || valuation.strike <= 0.0
        || !valuation.years.is_finite()
        || valuation.years <= 0.0
        || !adjusted_iv.is_finite()
        || adjusted_iv <= 0.0
    {
        return None;
    }
    let center =
        valuation.rates.dividend * valuation.years - valuation.rates.risk_free * valuation.years;
    let deviation = adjusted_iv * valuation.years.sqrt();
    if !center.is_finite() || !deviation.is_finite() {
        return None;
    }
    [-4.0, -2.0, -1.0, -0.5, -0.25, 0.0, 0.25, 0.5, 1.0, 2.0, 4.0]
        .into_iter()
        .map(|offset| quantize(valuation.strike * (center + offset * deviation).exp()))
        .collect()
}

fn sample(lower: i64, upper: i64, count: i128, extras: &[i64], tolerance: i64) -> Vec<i64> {
    let mut spots = extras.to_vec();
    spots.sort_unstable();
    spots.dedup();
    let span = i128::from(upper - lower);
    let intervals = count - 1;
    let uniform = (0..count)
        .map(|i| lower + ((span * i + intervals / 2) / intervals) as i64)
        .filter(|&spot| {
            let from = spots.partition_point(|&x| x < spot.saturating_sub(tolerance));
            spots
                .get(from)
                .is_none_or(|&x| x > spot.saturating_add(tolerance))
        })
        .collect::<Vec<_>>();
    spots.extend(uniform);
    spots.sort_unstable();
    spots.dedup();
    spots
}
