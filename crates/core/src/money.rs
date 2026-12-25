#[cfg(verus_keep_ghost)]
use crate::{fits_i128, narrow_spec};

use crate::payoff::narrow;
use crate::{
    Cash, MoneyCents, PayoffBound, PayoffError, PositionSide, Price, PriceEffect, RationalSpot,
};
use vstd::prelude::*;

verus! {

pub open spec fn entry_cash_value(
    limit: Price,
    units: u32,
    multiplier: u32,
    effect: PriceEffect,
) -> int {
    let debit = (limit as int) * (units as int) * (multiplier as int);
    match effect {
        PriceEffect::Debit => debit,
        PriceEffect::Credit => -debit,
        PriceEffect::Even => 0,
    }
}

/// Signed cash for a single net limit and a common contract multiplier.
pub fn entry_cash(limit: Price, units: u32, multiplier: u32, effect: PriceEffect) -> (r: Result<
    Cash,
    PayoffError,
>)
    ensures
        r == if limit < 0 || units == 0 || multiplier == 0 || (limit == 0) != (effect
            == PriceEffect::Even) {
            Err(PayoffError::InvalidInput)
        } else {
            narrow_spec(entry_cash_value(limit, units, multiplier, effect))
        },
{
    if limit < 0 || units == 0 || multiplier == 0 || (limit == 0) != (effect == PriceEffect::Even) {
        return Err(PayoffError::InvalidInput);
    }
    assert(0 <= (limit as int) * units <= (i64::MAX as int) * (u32::MAX as int))
        by (nonlinear_arith)
        requires
            0 <= limit <= i64::MAX,
            0 <= units <= u32::MAX,
    ;
    let value = limit as i128 * units as i128;
    assert(0 <= value <= (i64::MAX as int) * (u32::MAX as int)) by (nonlinear_arith)
        requires
            0 <= limit <= i64::MAX,
            0 <= units <= u32::MAX,
            value == (limit as int) * units,
    ;
    assert(0 <= (value as int) * multiplier <= i128::MAX) by (nonlinear_arith)
        requires
            0 <= value <= (i64::MAX as int) * (u32::MAX as int),
            0 <= multiplier <= u32::MAX,
    ;
    let debit = value * multiplier as i128;
    narrow(
        match effect {
            PriceEffect::Debit => debit,
            PriceEffect::Credit => -debit,
            PriceEffect::Even => 0,
        },
    )
}

pub open spec fn abs_int(x: int) -> int {
    if x < 0 {
        -x
    } else {
        x
    }
}

pub open spec fn rounded_ratio(value: int, denominator: int) -> int {
    (abs_int(value) + denominator / 2) / denominator
}

pub open spec fn accounting_cents(value: int) -> int {
    signed_rounded_ratio(value, 100)
}

fn rounded_magnitude(value: i128, denominator: i128) -> (r: u128)
    requires
        denominator > 0,
    ensures
        r as int == rounded_ratio(value as int, denominator as int),
{
    let magnitude = if value < 0 {
        (-(value + 1)) as u128 + 1
    } else {
        value as u128
    };
    let denominator = denominator as u128;
    (magnitude + denominator / 2) / denominator
}

pub open spec fn signed_rounded_ratio(value: int, denominator: int) -> int {
    let magnitude = rounded_ratio(value, denominator);
    if value < 0 {
        -magnitude
    } else {
        magnitude
    }
}

fn rounded_signed(value: i128, denominator: i128) -> (r: Result<i64, PayoffError>)
    requires
        denominator > 0,
    ensures
        r == narrow_spec(signed_rounded_ratio(value as int, denominator as int)),
{
    let rounded = rounded_magnitude(value, denominator);
    if value < 0 {
        if rounded > i64::MAX as u128 + 1 {
            return Err(PayoffError::Overflow);
        }
        narrow(-(rounded as i128))
    } else {
        if rounded > i64::MAX as u128 {
            return Err(PayoffError::Overflow);
        }
        narrow(rounded as i128)
    }
}

/// Round an exact breakeven to a spot tick, with ties away from zero.
pub fn round_spot(spot: RationalSpot) -> (r: Option<Price>)
    ensures
        r == if spot.denominator <= 0 {
            None
        } else {
            narrow_spec(signed_rounded_ratio(spot.numerator as int, spot.denominator as int)).ok()
        },
{
    if spot.denominator <= 0 {
        return None;
    }
    rounded_signed(spot.numerator, spot.denominator).ok()
}

/// Converts a finite payoff bound to cents and preserves an unbounded result.
pub fn bound_to_cents(bound: PayoffBound) -> (r: Result<Option<MoneyCents>, PayoffError>)
    ensures
        r == match bound {
            PayoffBound::Unbounded => Ok(None),
            PayoffBound::Finite(value) => match narrow_spec(accounting_cents(value as int)) {
                Ok(cents) => Ok(Some(cents)),
                Err(error) => Err(error),
            },
        },
{
    match bound {
        PayoffBound::Unbounded => Ok(None),
        PayoffBound::Finite(value) => Ok(Some(rounded_signed(value, 100)?)),
    }
}

/// Signed position value in cents, allowing either long or short quantities.
pub fn position_cash(price: Price, quantity: i64, multiplier: u32) -> (r: Result<
    MoneyCents,
    PayoffError,
>)
    ensures
        r == if price < 0 || multiplier == 0 {
            Err(PayoffError::InvalidInput)
        } else {
            let value = (price as int) * (quantity as int) * (multiplier as int);
            if !fits_i128(value) {
                Err(PayoffError::Overflow)
            } else {
                narrow_spec(accounting_cents(value))
            }
        },
{
    if price < 0 || multiplier == 0 {
        return Err(PayoffError::InvalidInput);
    }
    assert(i128::MIN <= (price as int) * quantity <= i128::MAX) by (nonlinear_arith)
        requires
            0 <= price <= i64::MAX,
            i64::MIN <= quantity <= i64::MAX,
    ;
    let amount = price as i128 * quantity as i128;
    match amount.checked_mul(multiplier as i128) {
        Some(value) => rounded_signed(value, 100),
        None => Err(PayoffError::Overflow),
    }
}

/// Subtract cost from value in accounting cents.
pub fn cash_difference(value: MoneyCents, cost: MoneyCents) -> (r: Option<MoneyCents>)
    ensures
        r == narrow_spec(value as int - cost as int).ok(),
{
    value.checked_sub(cost)
}

pub closed spec fn cash_prefix(values: Seq<MoneyCents>, count: nat) -> Option<int>
    decreases count,
{
    if count == 0 {
        Some(0)
    } else {
        match cash_prefix(values, (count - 1) as nat) {
            Some(total) => {
                let next = total + values[count - 1];
                if i64::MIN <= next <= i64::MAX {
                    Some(next)
                } else {
                    None
                }
            },
            None => None,
        }
    }
}

proof fn cash_prefix_overflow(values: Seq<MoneyCents>, first: nat, count: nat)
    requires
        first <= count,
        cash_prefix(values, first).is_none(),
    ensures
        cash_prefix(values, count).is_none(),
    decreases count - first,
{
    if first < count {
        cash_prefix_overflow(values, first, (count - 1) as nat);
    }
}

/// Sum cents in input order, failing on any overflowing subtotal.
pub fn cash_total(values: &[MoneyCents]) -> (r: Option<MoneyCents>)
    ensures
        r == match cash_prefix(values@, values.len() as nat) {
            Some(total) => Some(total as i64),
            None => None,
        },
{
    let mut total = 0i64;
    let mut i = 0;
    while i < values.len()
        invariant
            i <= values.len(),
            cash_prefix(values@, i as nat) == Some(total as int),
        decreases values.len() - i,
    {
        let Some(next) = total.checked_add(values[i]) else {
            assert(cash_prefix(values@, (i + 1) as nat).is_none());
            proof {
                cash_prefix_overflow(values@, (i + 1) as nat, values.len() as nat);
            }
            return None;
        };
        assert(cash_prefix(values@, (i + 1) as nat) == Some(next as int));
        total = next;
        i += 1;
    }
    Some(total)
}

/// Midpoint of a usable quote, rounded down to a price tick.
pub fn quote_midpoint(bid: Option<Price>, ask: Option<Price>) -> (r: Option<Price>)
    ensures
        r == match (bid, ask) {
            (Some(b), Some(a)) if 0 <= b <= a && a > 0 => {
                Some(((b as int + a as int) / 2) as Price)
            },
            _ => None,
        },
{
    let (Some(bid), Some(ask)) = (bid, ask) else {
        return None;
    };
    if bid < 0 || bid > ask || ask <= 0 {
        return None;
    }
    let total = bid as u64 + ask as u64;
    Some((total / 2) as Price)
}

/// True when the distance exceeds both the fixed threshold and half the midpoint.
pub fn limit_far_from_mid(limit: Price, mid: Price, opposite: bool, threshold: Price) -> (r: bool)
    ensures
        r == {
            let distance = if opposite {
                limit as int + mid as int
            } else {
                abs_int(limit as int - mid as int)
            };
            mid >= 0 && distance > threshold && distance > (mid as int) / 2
        },
{
    if mid < 0 {
        return false;
    }
    let limit = limit as i128;
    let midpoint = mid as i128;
    let distance = if opposite {
        limit + midpoint
    } else if limit >= midpoint {
        limit - midpoint
    } else {
        midpoint - limit
    };
    distance > threshold as i128 && distance > (mid as u64 / 2) as i128
}

#[derive(Debug, Clone, Copy)]
pub struct PriceFill {
    pub price: Price,
    pub quantity: u32,
    pub side: PositionSide,
}

pub open spec fn net_fill_value(fill: PriceFill) -> int {
    let value = (fill.price as int) * fill.quantity;
    if fill.side == PositionSide::Long {
        value
    } else {
        -value
    }
}

#[verifier::opaque]
pub open spec fn net_fills(fills: Seq<PriceFill>, n: int) -> Result<int, PayoffError>
    decreases n,
{
    if n <= 0 {
        Ok(0)
    } else {
        match net_fills(fills, n - 1) {
            Err(error) => Err(error),
            Ok(prior) => {
                let fill = fills[n - 1];
                let next = prior + net_fill_value(fill);
                if fill.price < 0 || fill.quantity == 0 {
                    Err(PayoffError::InvalidInput)
                } else if !fits_i128(next) {
                    Err(PayoffError::Overflow)
                } else {
                    Ok(next)
                }
            },
        }
    }
}

proof fn keep_fill_error(fills: Seq<PriceFill>, i: int, n: int)
    requires
        0 <= i <= n,
        net_fills(fills, i).is_err(),
    ensures
        net_fills(fills, n) == net_fills(fills, i),
    decreases n - i,
{
    reveal(net_fills);
    if i < n {
        keep_fill_error(fills, i, n - 1);
    }
}

fn net_price_total(fills: &[PriceFill]) -> (r: Result<i128, PayoffError>)
    ensures
        match r {
            Ok(net) => net_fills(fills@, fills.len() as int) == Ok(net as int),
            Err(error) => net_fills(fills@, fills.len() as int) == Err(error),
        },
{
    reveal(net_fills);
    let mut net = 0i128;
    let mut i = 0;
    while i < fills.len()
        invariant
            i <= fills.len(),
            net_fills(fills@, i as int) == Ok(net as int),
        decreases fills.len() - i,
    {
        reveal(net_fills);
        let fill = fills[i];
        if fill.price < 0 || fill.quantity == 0 {
            assert(net_fills(fills@, i as int + 1) == Err(PayoffError::InvalidInput));
            proof {
                keep_fill_error(fills@, i as int + 1, fills.len() as int);
            }
            return Err(PayoffError::InvalidInput);
        }
        assert(0 <= (fill.price as int) * fill.quantity <= i128::MAX) by (nonlinear_arith)
            requires
                0 <= fill.price <= i64::MAX,
                0 <= fill.quantity <= u32::MAX,
        ;
        let value = fill.price as i128 * fill.quantity as i128;
        let signed = if fill.side == PositionSide::Long {
            value
        } else {
            -value
        };
        let Some(next) = net.checked_add(signed) else {
            assert(net_fills(fills@, i as int + 1) == Err(PayoffError::Overflow));
            proof {
                keep_fill_error(fills@, i as int + 1, fills.len() as int);
            }
            return Err(PayoffError::Overflow);
        };
        net = next;
        i += 1;
    }
    Ok(net)
}

/// Returns the unsigned average net price in ticks, rounding half up. The
/// caller first matches fills to ticket legs and confirms the filled unit count.
pub fn average_fill_price(fills: &[PriceFill], units: u32) -> (r: Result<Price, PayoffError>)
    ensures
        r == if units == 0 || fills.len() == 0 {
            Err(PayoffError::InvalidInput)
        } else {
            match net_fills(fills@, fills.len() as int) {
                Ok(net) => narrow_spec(rounded_ratio(net, units as int)),
                Err(error) => Err(error),
            }
        },
{
    if units == 0 || fills.is_empty() {
        return Err(PayoffError::InvalidInput);
    }
    let net = net_price_total(fills)?;
    let rounded = rounded_magnitude(net, units as i128);
    if rounded > i64::MAX as u128 {
        Err(PayoffError::Overflow)
    } else {
        Ok(rounded as i64)
    }
}

/// Signed net price of quantity-weighted buy and sell legs.
pub fn net_package_price(legs: &[PriceFill]) -> (r: Result<Price, PayoffError>)
    ensures
        r == match net_fills(legs@, legs.len() as int) {
            Ok(net) => narrow_spec(net),
            Err(error) => Err(error),
        },
{
    narrow(net_price_total(legs)?)
}

/// Midpoint of signed package prices, with ties away from zero.
pub fn package_midpoint(natural: Price, passive: Price) -> (r: Result<Price, PayoffError>)
    ensures
        r == narrow_spec(signed_rounded_ratio(natural as int + passive as int, 2)),
{
    rounded_signed(natural as i128 + passive as i128, 2)
}

} // verus!
