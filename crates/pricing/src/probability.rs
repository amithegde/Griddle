use crate::model::{d_values, normal_pdf};
use crate::{Rates, normal_cdf};

const SMILE_MIN: f64 = 0.01;
const SMILE_MAX: f64 = 3.0;
/// In standard deviations of the terminal spot.
const REACH: f64 = 0.25;

/// The risk-neutral probability that the terminal spot lands in the profit
/// bands, given as (low, high) in points with None for no upper end.
///
/// `smile` holds (strike, IV) points. IV is a local line through them, flat
/// outside them and clamped to [0.01, 3.0]. Returns None without a positive
/// spot and horizon or a usable smile.
pub fn profit_probability(
    bands: &[(f64, Option<f64>)],
    spot: f64,
    years: f64,
    rates: Rates,
    smile: &[(f64, f64)],
) -> Option<f64> {
    let usable = |value: f64| value.is_finite() && value > 0.0;
    if !usable(spot)
        || !usable(years)
        || !rates.is_finite()
        || smile.is_empty()
        || !smile.iter().all(|&(k, iv)| usable(k) && usable(iv))
    {
        return None;
    }
    let smile = Smile::new(smile, spot, years);
    let below = |strike: f64| {
        if strike <= 0.0 {
            return 0.0;
        }
        if !strike.is_finite() {
            return 1.0;
        }
        let (volatility, slope) = smile.at(strike);
        let deviation = volatility * years.sqrt();
        let drift = (rates.risk_free - rates.dividend) * years;
        let (d1, d2) = d_values(spot, strike, drift, deviation);
        let vega = spot * (-rates.dividend * years).exp() * normal_pdf(d1) * years.sqrt();
        let skew = (rates.risk_free * years).exp() * vega * slope;
        (normal_cdf(-d2) + skew).clamp(0.0, 1.0)
    };
    let total: f64 = bands
        .iter()
        .map(|&(low, high)| high.map_or(1.0, below) - below(low))
        .sum();
    total.is_finite().then_some(total.clamp(0.0, 1.0))
}

/// Strikes ascending and unique.
struct Smile {
    points: Vec<(f64, f64)>,
    /// Slopes are read over at least this many points of strike, so that
    /// quote noise between neighboring strikes does not count as skew.
    reach: f64,
}

impl Smile {
    /// Averages the IVs that share a strike.
    fn new(points: &[(f64, f64)], spot: f64, years: f64) -> Self {
        let mut sorted = points.to_vec();
        sorted.sort_by(|left, right| left.0.total_cmp(&right.0));
        let points: Vec<_> = sorted
            .chunk_by(|left, right| left.0 == right.0)
            .map(|same| {
                let sum: f64 = same.iter().map(|point| point.1).sum();
                (same[0].0, sum / same.len() as f64)
            })
            .collect();
        let nearest = points
            .iter()
            .min_by(|left, right| (left.0 - spot).abs().total_cmp(&(right.0 - spot).abs()))
            .map_or(0.0, |point| point.1);
        Self {
            points,
            reach: REACH * spot * nearest * years.sqrt(),
        }
    }

    /// The IV at a strike and its slope per point of strike.
    fn at(&self, strike: f64) -> (f64, f64) {
        let (volatility, slope) = self.raw(strike);
        if (SMILE_MIN..=SMILE_MAX).contains(&volatility) {
            (volatility, slope)
        } else {
            (volatility.clamp(SMILE_MIN, SMILE_MAX), 0.0)
        }
    }

    fn raw(&self, strike: f64) -> (f64, f64) {
        let points = &self.points;
        let (first, last) = (points[0], points[points.len() - 1]);
        if strike <= first.0 {
            return (first.1, 0.0);
        }
        if strike >= last.0 {
            return (last.1, 0.0);
        }
        let from = points.partition_point(|point| point.0 < strike - self.reach);
        let to = points.partition_point(|point| point.0 <= strike + self.reach);
        let near = &points[from..to];
        if near.len() > 2 && near[near.len() - 1].0 - near[0].0 >= self.reach {
            return fit(near, strike);
        }
        let above = points.partition_point(|point| point.0 <= strike);
        let (low, high) = (points[above - 1], points[above]);
        let slope = (high.1 - low.1) / (high.0 - low.0);
        let volatility = low.1 + slope * (strike - low.0);
        if high.0 - low.0 >= self.reach {
            (volatility, slope)
        } else {
            (volatility, 0.0)
        }
    }
}

/// The least-squares line through the points, read at a strike.
fn fit(points: &[(f64, f64)], strike: f64) -> (f64, f64) {
    let count = points.len() as f64;
    let middle = points.iter().map(|point| point.0).sum::<f64>() / count;
    let mean = points.iter().map(|point| point.1).sum::<f64>() / count;
    let (cross, square) = points.iter().fold((0.0, 0.0), |(cross, square), point| {
        let from = point.0 - middle;
        (cross + from * (point.1 - mean), square + from * from)
    });
    let slope = cross / square;
    (mean + slope * (strike - middle), slope)
}
