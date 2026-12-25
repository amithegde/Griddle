//! European option pricing and scenario sampling for Griddle.
//!
//! Version 1 uses European Black–Scholes–Merton for American contracts as
//! well. Callers can flag those live valuations as estimates using
//! [`OptionLeg::is_estimated_at`]. Calendar resolution and signed position
//! aggregation belong to callers.

mod curve;
mod greeks;
mod grid;
mod model;
mod probability;

pub use curve::{
    CurveDates, IV_MULTIPLIERS, LegValues, OptionLeg, Volatility, VolatilitySource, leg_value,
    leg_values, scaled_volatility, select_volatilities,
};
pub use greeks::{Greeks, greeks};
pub use grid::{HALF_DAY_MS, atm_volatility, chart_grid, mixed_expiry_grid, transition_spots};
pub use model::{
    POINT_SCALE, ParityPair, Rates, Side, Valuation, black_scholes, carry_rate, chain_carry,
    forward_rates, implied_volatility, normal_cdf, quantize, select_rates, years_to_expiry,
};
pub use probability::profit_probability;

#[cfg(test)]
mod tests;
