//! Pure, fixed-point order and payoff domain.
mod lifecycle;
mod money;
mod orders;
mod payoff;
mod symbols;

pub use lifecycle::*;
pub use money::*;
pub use orders::*;
pub use payoff::*;
pub use symbols::*;

/// Ten-thousandths of a point.
pub type Price = i64;
/// Hundredths of a dollar.
pub type MoneyCents = i64;
pub type UnixMillis = i64;
