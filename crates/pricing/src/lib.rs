//! European option pricing and scenario sampling for Griddle.
//!
//! Version 1 uses European Black–Scholes–Merton for American contracts as
//! well. Callers can flag those live valuations as estimates using
//! [`OptionLeg::is_estimated_at`]. Calendar resolution and signed position
//! aggregation belong to callers.

mod curve;
mod grid;
mod model;

pub use curve::{
    CurveDates, LegValues, OptionLeg, Volatility, VolatilitySource, leg_values, select_volatilities,
};
pub use grid::{atm_volatility, chart_grid, mixed_expiry_grid, transition_spots};
pub use model::{
    POINT_SCALE, ParityPair, Rates, Side, Valuation, black_scholes, carry_rate, implied_volatility,
    normal_cdf, quantize, select_rates, years_to_expiry,
};

#[cfg(test)]
mod tests;
