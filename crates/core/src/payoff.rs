use crate::{MoneyCents, Price, Right, UnixMillis};
use vstd::prelude::*;

#[path = "expiry_proofs.rs"]
mod expiry_proofs;
#[cfg(verus_keep_ghost)]
pub use expiry_proofs::*;

#[cfg(verus_keep_ghost)]
#[path = "geometry_proofs.rs"]
mod geometry_proofs;
#[cfg(verus_keep_ghost)]
pub use geometry_proofs::*;

verus! {

/// Exact cash and P/L in ten-thousandths of a dollar.
pub type Cash = i64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub enum PositionSide {
    Long,
    Short,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub struct PayoffLeg {
    pub strike: Price,
    pub right: Right,
    pub side: PositionSide,
    pub quantity: u32,
    pub multiplier: u32,
    pub settlement_at: UnixMillis,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub struct PayoffTerms {
    pub stock_shares: i64,
    /// Signed cost basis in Cash units. A credit has a negative sign.
    pub entry_debit: Cash,
    pub fees: Cash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub struct CurvePoint {
    pub spot: Price,
    pub pnl: Cash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub enum TailSlope {
    /// Cash units per spot price unit. Use a positive denominator.
    Known { numerator: i64, denominator: u32 },
    Indeterminate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayoffCurve {
    pub nodes: Vec<CurvePoint>,
    pub tail: TailSlope,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub enum PayoffError {
    InvalidInput,
    MixedExpiry,
    Overflow,
}

pub open spec fn fits_i128(x: int) -> bool {
    i128::MIN <= x <= i128::MAX
}

pub open spec fn fits_cash(x: int) -> bool {
    i64::MIN <= x <= i64::MAX
}

pub open spec fn intrinsic_spec(spot: Price, strike: Price, right: Right) -> int {
    if right == Right::Call {
        if spot > strike {
            spot - strike
        } else {
            0int
        }
    } else {
        if strike > spot {
            strike - spot
        } else {
            0int
        }
    }
}

pub fn intrinsic(spot: Price, strike: Price, right: Right) -> (r: Result<Price, PayoffError>)
    ensures
        r == if spot < 0 || strike <= 0 {
            Err(PayoffError::InvalidInput)
        } else {
            Ok(intrinsic_spec(spot, strike, right) as i64)
        },
{
    if spot < 0 || strike <= 0 {
        return Err(PayoffError::InvalidInput);
    }
    Ok(
        if right == Right::Call {
            if spot > strike {
                spot - strike
            } else {
                0
            }
        } else if strike > spot {
            strike - spot
        } else {
            0
        },
    )
}

pub open spec fn weight(leg: PayoffLeg) -> int {
    let size = (leg.quantity as int) * leg.multiplier;
    if leg.side == PositionSide::Long {
        size
    } else {
        -size
    }
}

pub open spec fn leg_valid(leg: PayoffLeg) -> bool {
    leg.strike > 0 && leg.quantity > 0 && leg.multiplier > 0
}

#[derive(Debug, Clone, Copy)]
pub enum Values<'a> {
    Intrinsic,
    /// One nonnegative fixed-point option price per leg in input order.
    Quantized(&'a [Price]),
}

pub open spec fn input_ok(
    legs: Seq<PayoffLeg>,
    terms: PayoffTerms,
    spot: Price,
    values: Values,
) -> bool {
    terms.fees >= 0 && spot >= 0 && legs.len() > 0 && match values {
        Values::Intrinsic => true,
        Values::Quantized(v) => v@.len() == legs.len(),
    }
}

pub open spec fn cash_base(terms: PayoffTerms, spot: Price) -> int {
    (terms.stock_shares as int) * spot - terms.entry_debit - terms.fees
}

pub open spec fn leg_value(leg: PayoffLeg, values: Values, i: int, spot: Price) -> int {
    match values {
        Values::Intrinsic => intrinsic_spec(spot, leg.strike, leg.right),
        Values::Quantized(v) => v@[i] as int,
    }
}

pub open spec fn advance(
    prior: Result<int, PayoffError>,
    leg: PayoffLeg,
    expiry: UnixMillis,
    values: Values,
    i: int,
    spot: Price,
) -> Result<int, PayoffError> {
    match prior {
        Err(error) => Err(error),
        Ok(total) => {
            let value = leg_value(leg, values, i, spot);
            let contribution = weight(leg) * value;
            let next = total + contribution;
            if !leg_valid(leg) || value < 0 {
                Err(PayoffError::InvalidInput)
            } else if values is Intrinsic && leg.settlement_at != expiry {
                Err(PayoffError::MixedExpiry)
            } else if !fits_i128(contribution) || !fits_i128(next) {
                Err(PayoffError::Overflow)
            } else {
                Ok(next)
            }
        },
    }
}

#[verifier::opaque]
pub open spec fn accumulation(
    legs: Seq<PayoffLeg>,
    terms: PayoffTerms,
    spot: Price,
    values: Values,
    i: int,
) -> Result<int, PayoffError>
    decreases i,
{
    if i <= 0 {
        Ok(cash_base(terms, spot))
    } else {
        advance(
            accumulation(legs, terms, spot, values, i - 1),
            legs[i - 1],
            legs[0].settlement_at,
            values,
            i - 1,
            spot,
        )
    }
}

pub open spec fn narrow_spec(value: int) -> Result<Cash, PayoffError> {
    if fits_cash(value) {
        Ok(value as i64)
    } else {
        Err(PayoffError::Overflow)
    }
}

pub(crate) fn narrow(value: i128) -> (r: Result<Cash, PayoffError>)
    ensures
        r == narrow_spec(value as int),
{
    if value < i64::MIN as i128 || value > i64::MAX as i128 {
        Err(PayoffError::Overflow)
    } else {
        Ok(value as i64)
    }
}

/// Convert accounting cents to exact calculation units.
pub fn cash_from_cents(cents: MoneyCents) -> (r: Result<Cash, PayoffError>)
    ensures
        r == narrow_spec(cents * 100),
{
    narrow(cents as i128 * 100)
}

pub open spec fn rounded_cents(value: i128) -> int {
    if value < 0 {
        -((-(value as int) + 50) / 100)
    } else {
        (value as int + 50) / 100
    }
}

/// Round exact calculation units to cents, with ties away from zero.
pub fn cash_to_cents(value: Cash) -> (r: MoneyCents)
    ensures
        r == rounded_cents(value as i128),
{
    let absolute = if value < 0 {
        -(value as i128)
    } else {
        value as i128
    };
    let rounded = ((absolute + 50) / 100) as i64;
    if value < 0 {
        -rounded
    } else {
        rounded
    }
}

pub open spec fn payoff_spec(
    legs: Seq<PayoffLeg>,
    terms: PayoffTerms,
    spot: Price,
    values: Values,
) -> Result<Cash, PayoffError> {
    if !input_ok(legs, terms, spot, values) {
        Err(PayoffError::InvalidInput)
    } else {
        match accumulation(legs, terms, spot, values, legs.len() as int) {
            Err(error) => Err(error),
            Ok(value) => narrow_spec(value),
        }
    }
}

proof fn stock_bounds(shares: i64, spot: Price)
    requires
        spot >= 0,
    ensures
        -85_070_591_730_234_615_865_843_651_857_942_052_864int <= (shares as int) * spot
            <= 85_070_591_730_234_615_865_843_651_857_942_052_864int,
{
    assert(-85_070_591_730_234_615_865_843_651_857_942_052_864int <= (shares as int) * spot
        <= 85_070_591_730_234_615_865_843_651_857_942_052_864int) by (nonlinear_arith)
        requires
            i64::MIN <= shares <= i64::MAX,
            0 <= spot <= i64::MAX,
    ;
}

fn signed_weight(leg: PayoffLeg) -> (r: i128)
    ensures
        r == weight(leg),
        -18_446_744_073_709_551_615int <= r <= 18_446_744_073_709_551_615int,
{
    assert(0 <= (leg.quantity as int) * leg.multiplier <= 18_446_744_073_709_551_615int)
        by (nonlinear_arith)
        requires
            0 <= leg.quantity <= u32::MAX,
            0 <= leg.multiplier <= u32::MAX,
    ;
    let size = (leg.quantity as i128) * (leg.multiplier as i128);
    if leg.side == PositionSide::Long {
        size
    } else {
        -size
    }
}

/// Intrinsic uses one settlement instant. Quantized values may combine expiries.
pub fn payoff_at(legs: &[PayoffLeg], terms: PayoffTerms, spot: Price, values: Values) -> (r: Result<
    Cash,
    PayoffError,
>)
    ensures
        r == payoff_spec(legs@, terms, spot, values),
{
    reveal(accumulation);
    let n = legs.len();
    if terms.fees < 0 || spot < 0 || n == 0 {
        return Err(PayoffError::InvalidInput);
    }
    if matches!(values, Values::Quantized(v) if v.len() != n) {
        return Err(PayoffError::InvalidInput);
    }
    proof {
        stock_bounds(terms.stock_shares, spot);
    }
    let mut total = terms.stock_shares as i128 * spot as i128 - terms.entry_debit as i128
        - terms.fees as i128;
    let expiry = legs[0].settlement_at;
    let mut i = 0;
    while i < n
        invariant
            i <= n == legs.len(),
            input_ok(legs@, terms, spot, values),
            expiry == legs@[0].settlement_at,
            accumulation(legs@, terms, spot, values, i as int) == Ok(total as int),
        decreases n - i,
    {
        reveal(accumulation);
        let leg = legs[i];
        if leg.strike <= 0 || leg.quantity == 0 || leg.multiplier == 0 {
            assert(accumulation(legs@, terms, spot, values, i as int + 1) == Err(
                PayoffError::InvalidInput,
            ));
            proof {
                propagate_error(legs@, terms, spot, values, i as int + 1, n as int);
            }
            return Err(PayoffError::InvalidInput);
        }
        let value = match values {
            Values::Intrinsic => match intrinsic(spot, leg.strike, leg.right) {
                Ok(value) => value,
                Err(error) => {
                    assert(false);
                    return Err(error);
                },
            },
            Values::Quantized(v) => v[i],
        };
        if value < 0 {
            assert(accumulation(legs@, terms, spot, values, i as int + 1) == Err(
                PayoffError::InvalidInput,
            ));
            proof {
                propagate_error(legs@, terms, spot, values, i as int + 1, n as int);
            }
            return Err(PayoffError::InvalidInput);
        }
        if matches!(values, Values::Intrinsic) && leg.settlement_at != expiry {
            assert(accumulation(legs@, terms, spot, values, i as int + 1) == Err(
                PayoffError::MixedExpiry,
            ));
            proof {
                propagate_error(legs@, terms, spot, values, i as int + 1, n as int);
            }
            return Err(PayoffError::MixedExpiry);
        }
        let Some(contribution) = signed_weight(leg).checked_mul(value as i128) else {
            assert(accumulation(legs@, terms, spot, values, i as int + 1) == Err(
                PayoffError::Overflow,
            ));
            proof {
                propagate_error(legs@, terms, spot, values, i as int + 1, n as int);
            }
            return Err(PayoffError::Overflow);
        };
        let Some(next) = total.checked_add(contribution) else {
            assert(accumulation(legs@, terms, spot, values, i as int + 1) == Err(
                PayoffError::Overflow,
            ));
            proof {
                propagate_error(legs@, terms, spot, values, i as int + 1, n as int);
            }
            return Err(PayoffError::Overflow);
        };
        total = next;
        i += 1;
    }
    narrow(total)
}

proof fn propagate_error(
    legs: Seq<PayoffLeg>,
    terms: PayoffTerms,
    spot: Price,
    values: Values,
    i: int,
    n: int,
)
    requires
        0 <= i <= n,
        accumulation(legs, terms, spot, values, i).is_err(),
    ensures
        accumulation(legs, terms, spot, values, n) == accumulation(legs, terms, spot, values, i),
    decreases n - i,
{
    reveal(accumulation);
    if n > i {
        propagate_error(legs, terms, spot, values, i, n - 1);
    }
}

pub open spec fn call_weight(leg: PayoffLeg) -> int {
    if leg.right == Right::Call {
        weight(leg)
    } else {
        0int
    }
}

pub open spec fn tail_sum(legs: Seq<PayoffLeg>, n: int, stock_shares: i64) -> int
    decreases n,
{
    if n <= 0 {
        stock_shares as int
    } else {
        tail_sum(legs, n - 1, stock_shares) + call_weight(legs[n - 1])
    }
}

pub open spec fn tail_prefix_fits(legs: Seq<PayoffLeg>, stock_shares: i64, n: int) -> bool {
    forall|i: int| 0 <= i <= n ==> fits_i128(#[trigger] tail_sum(legs, i, stock_shares))
}

/// The exact right-tail slope, including the position in stock shares.
pub fn expiry_tail(legs: &[PayoffLeg], stock_shares: i64) -> (r: Result<i64, PayoffError>)
    ensures
        r == if !tail_prefix_fits(legs@, stock_shares, legs.len() as int) {
            Err(PayoffError::Overflow)
        } else {
            narrow_spec(tail_sum(legs@, legs.len() as int, stock_shares))
        },
{
    let mut total = stock_shares as i128;
    let mut i = 0;
    while i < legs.len()
        invariant
            i <= legs.len(),
            total == tail_sum(legs@, i as int, stock_shares),
            tail_prefix_fits(legs@, stock_shares, i as int),
        decreases legs.len() - i,
    {
        let leg = legs[i];
        if leg.right == Right::Call {
            let Some(next) = total.checked_add(signed_weight(leg)) else {
                assert(!fits_i128(tail_sum(legs@, i as int + 1, stock_shares)));
                return Err(PayoffError::Overflow);
            };
            total = next;
        }
        assert(total == tail_sum(legs@, i as int + 1, stock_shares));
        i += 1;
    }
    narrow(total)
}

pub open spec fn candidate(
    legs: Seq<PayoffLeg>,
    end: int,
    start: Price,
    out: Option<Price>,
) -> bool {
    match out {
        None => forall|i: int| 0 <= i < end ==> #[trigger] legs[i].strike <= start,
        Some(next) => next > start && (exists|i: int|
            0 <= i < end && #[trigger] legs[i].strike == next) && (forall|i: int|
            0 <= i < end && #[trigger] legs[i].strike > start ==> next <= legs[i].strike),
    }
}

fn next_strike(legs: &[PayoffLeg], start: Price) -> (r: Option<Price>)
    ensures
        candidate(legs@, legs.len() as int, start, r),
{
    let mut i = 0;
    let mut next: Option<Price> = None;
    while i < legs.len()
        invariant
            i <= legs.len(),
            candidate(legs@, i as int, start, next),
        decreases legs.len() - i,
    {
        let strike = legs[i].strike;
        if strike > start {
            match next {
                Some(previous) if previous <= strike => {},
                _ => {
                    next = Some(strike);
                },
            }
        }
        i += 1;
    }
    next
}

pub open spec fn sorted_curve(nodes: Seq<CurvePoint>) -> bool {
    forall|i: int|
        0 <= i < nodes.len() ==> #[trigger] nodes[i].spot >= 0 && (i > 0 ==> nodes[i - 1].spot
            < nodes[i].spot)
}

pub open spec fn has_strike(legs: Seq<PayoffLeg>, spot: Price) -> bool {
    exists|i: int| 0 <= i < legs.len() && #[trigger] legs[i].strike == spot
}

pub open spec fn has_strike_node(nodes: Seq<CurvePoint>, spot: Price) -> bool {
    exists|i: int| 0 < i < nodes.len() && #[trigger] nodes[i].spot == spot
}

#[verifier::opaque]
pub open spec fn strike_nodes(legs: Seq<PayoffLeg>, nodes: Seq<CurvePoint>, spot: Price) -> bool {
    (forall|i: int| 0 < i < nodes.len() ==> has_strike(legs, #[trigger] nodes[i].spot)) && (forall|
        j: int,
    |
        0 <= j < legs.len() && 0 < #[trigger] legs[j].strike <= spot ==> has_strike_node(
            nodes,
            legs[j].strike,
        ))
}

#[verifier::opaque]
pub open spec fn exact_nodes(
    legs: Seq<PayoffLeg>,
    terms: PayoffTerms,
    nodes: Seq<CurvePoint>,
) -> bool {
    forall|i: int|
        0 <= i < nodes.len() ==> payoff_spec(
            legs,
            terms,
            #[trigger] nodes[i].spot,
            Values::Intrinsic,
        ) == Ok(nodes[i].pnl)
}

fn expiry_nodes(legs: &[PayoffLeg], terms: PayoffTerms, first: Cash) -> (r: Result<
    Vec<CurvePoint>,
    PayoffError,
>)
    requires
        payoff_spec(legs@, terms, 0, Values::Intrinsic) == Ok(first),
        legs.len() > 0,
        terms.fees >= 0,
        forall|i: int|
            0 <= i < legs.len() ==> leg_valid(#[trigger] legs@[i]) && legs@[i].settlement_at
                == legs@[0].settlement_at,
    ensures
        r.is_ok() ==> r.unwrap()@.len() > 0 && r.unwrap()@[0].spot == 0 && sorted_curve(r.unwrap()@)
            && strike_nodes(legs@, r.unwrap()@, i64::MAX) && exact_nodes(legs@, terms, r.unwrap()@),
        r.is_err() ==> r == Err(PayoffError::Overflow) && (exists|j: int|
            0 <= j < legs.len() && payoff_spec(
                legs@,
                terms,
                #[trigger] legs@[j].strike,
                Values::Intrinsic,
            ) == Err(PayoffError::Overflow)),
{
    let mut nodes = Vec::new();
    nodes.push(CurvePoint { spot: 0, pnl: first });
    proof {
        initial_node(legs@, terms, nodes@);
    }
    let mut spot = 0;
    loop
        invariant
            0 <= spot,
            nodes@.len() > 0,
            nodes@[0].spot == 0,
            nodes@.last().spot == spot,
            sorted_curve(nodes@),
            strike_nodes(legs@, nodes@, spot),
            exact_nodes(legs@, terms, nodes@),
            legs.len() > 0,
            terms.fees >= 0,
            forall|i: int|
                0 <= i < legs.len() ==> leg_valid(#[trigger] legs@[i]) && legs@[i].settlement_at
                    == legs@[0].settlement_at,
        decreases i64::MAX - spot,
    {
        let Some(next) = next_strike(legs, spot) else {
            proof {
                finish_strikes(legs@, nodes@, spot);
            }
            return Ok(nodes);
        };
        let pnl = match payoff_at(legs, terms, next, Values::Intrinsic) {
            Ok(pnl) => pnl,
            Err(error) => {
                proof {
                    only_overflow(legs@, terms, next, legs.len() as int);
                    assert(error == PayoffError::Overflow);
                    let j = choose|j: int|
                        0 <= j < legs.len() && #[trigger] legs@[j].strike == next;
                    assert(payoff_spec(legs@, terms, legs@[j].strike, Values::Intrinsic) == Err(
                        error,
                    ));
                }
                return Err(error);
            },
        };
        let ghost prior = nodes@;
        nodes.push(CurvePoint { spot: next, pnl });
        proof {
            let point = CurvePoint { spot: next, pnl };
            extend_strikes(legs@, prior, spot, point);
            extend_exact_nodes(legs@, terms, prior, point);
        }
        spot = next;
    }
}

proof fn initial_node(legs: Seq<PayoffLeg>, terms: PayoffTerms, nodes: Seq<CurvePoint>)
    requires
        nodes.len() == 1,
        nodes[0].spot == 0,
        payoff_spec(legs, terms, 0, Values::Intrinsic) == Ok(nodes[0].pnl),
    ensures
        strike_nodes(legs, nodes, 0),
        exact_nodes(legs, terms, nodes),
{
    reveal(strike_nodes);
    reveal(exact_nodes);
}

proof fn extend_exact_nodes(
    legs: Seq<PayoffLeg>,
    terms: PayoffTerms,
    prior: Seq<CurvePoint>,
    point: CurvePoint,
)
    requires
        exact_nodes(legs, terms, prior),
        payoff_spec(legs, terms, point.spot, Values::Intrinsic) == Ok(point.pnl),
    ensures
        exact_nodes(legs, terms, prior.push(point)),
{
    reveal(exact_nodes);
    let nodes = prior.push(point);
    assert forall|i: int| 0 <= i < nodes.len() implies payoff_spec(
        legs,
        terms,
        #[trigger] nodes[i].spot,
        Values::Intrinsic,
    ) == Ok(nodes[i].pnl) by {
        if i < prior.len() {
            assert(nodes[i] == prior[i]);
        }
    }
}

proof fn finish_strikes(legs: Seq<PayoffLeg>, nodes: Seq<CurvePoint>, spot: Price)
    requires
        strike_nodes(legs, nodes, spot),
        candidate(legs, legs.len() as int, spot, None),
    ensures
        strike_nodes(legs, nodes, i64::MAX),
{
    reveal(strike_nodes);
    assert forall|j: int|
        0 <= j < legs.len() && 0 < #[trigger] legs[j].strike <= i64::MAX implies has_strike_node(
        nodes,
        legs[j].strike,
    ) by {
        assert(legs[j].strike <= spot);
        assert(has_strike_node(nodes, legs[j].strike));
    }
}

proof fn extend_strikes(
    legs: Seq<PayoffLeg>,
    prior: Seq<CurvePoint>,
    spot: Price,
    point: CurvePoint,
)
    requires
        strike_nodes(legs, prior, spot),
        candidate(legs, legs.len() as int, spot, Some(point.spot)),
        prior.len() > 0,
    ensures
        strike_nodes(legs, prior.push(point), point.spot),
{
    reveal(strike_nodes);
    let nodes = prior.push(point);
    let next = point.spot;
    assert forall|i: int| 0 < i < nodes.len() implies has_strike(
        legs,
        #[trigger] nodes[i].spot,
    ) by {
        if i < prior.len() {
            assert(prior[i] == nodes[i]);
            assert(has_strike(legs, prior[i].spot));
        } else {
            assert(nodes[i].spot == next);
            assert(has_strike(legs, next));
        }
    }
    assert forall|j: int|
        0 <= j < legs.len() && 0 < #[trigger] legs[j].strike <= next implies has_strike_node(
        nodes,
        legs[j].strike,
    ) by {
        if legs[j].strike <= spot {
            assert(has_strike_node(prior, legs[j].strike));
            let i = choose|i: int|
                0 < i < prior.len() && #[trigger] prior[i].spot == legs[j].strike;
            assert(nodes[i] == prior[i]);
        } else {
            assert(legs[j].strike == next);
            assert(nodes[prior.len() as int].spot == next);
        }
    }
}

/// Nodes at zero and each distinct strike, in ascending order.
pub fn expiry_curve(legs: &[PayoffLeg], terms: PayoffTerms) -> (r: Result<PayoffCurve, PayoffError>)
    ensures
        r.is_ok() ==> {
            let curve = r.unwrap();
            curve.nodes@.len() > 0 && curve.nodes@[0].spot == 0 && sorted_curve(curve.nodes@)
                && strike_nodes(legs@, curve.nodes@, i64::MAX) && exact_nodes(
                legs@,
                terms,
                curve.nodes@,
            ) && expiry_linear(legs@, terms, curve.nodes@) && match curve.tail {
                TailSlope::Known { numerator, denominator } => denominator == 1 && numerator as int
                    == tail_sum(legs@, legs.len() as int, terms.stock_shares),
                TailSlope::Indeterminate => false,
            }
        },
        payoff_spec(legs@, terms, 0, Values::Intrinsic).is_err() ==> r == Err(
            payoff_spec(legs@, terms, 0, Values::Intrinsic).unwrap_err(),
        ),
        r == Err(PayoffError::MixedExpiry) ==> payoff_spec(legs@, terms, 0, Values::Intrinsic)
            == Err(PayoffError::MixedExpiry),
        r == Err(PayoffError::InvalidInput) ==> payoff_spec(legs@, terms, 0, Values::Intrinsic)
            == Err(PayoffError::InvalidInput),
        r == Err(PayoffError::Overflow) ==> payoff_spec(legs@, terms, 0, Values::Intrinsic) == Err(
            PayoffError::Overflow,
        ) || !tail_prefix_fits(legs@, terms.stock_shares, legs.len() as int) || !fits_cash(
            tail_sum(legs@, legs.len() as int, terms.stock_shares),
        ) || (exists|j: int|
            0 <= j < legs.len() && payoff_spec(
                legs@,
                terms,
                #[trigger] legs@[j].strike,
                Values::Intrinsic,
            ) == Err(PayoffError::Overflow)),
{
    let first = payoff_at(legs, terms, 0, Values::Intrinsic)?;
    proof {
        intrinsic_success_is_valid(legs@, terms, 0, legs.len() as int);
    }
    let slope = expiry_tail(legs, terms.stock_shares)?;
    let nodes = expiry_nodes(legs, terms, first)?;
    proof {
        prove_expiry_linear(legs@, terms, nodes@);
    }
    Ok(PayoffCurve { nodes, tail: TailSlope::Known { numerator: slope, denominator: 1 } })
}

proof fn intrinsic_success_is_valid(legs: Seq<PayoffLeg>, terms: PayoffTerms, spot: Price, n: int)
    requires
        0 <= n <= legs.len(),
        accumulation(legs, terms, spot, Values::Intrinsic, n).is_ok(),
    ensures
        forall|i: int|
            0 <= i < n ==> leg_valid(#[trigger] legs[i]) && legs[i].settlement_at
                == legs[0].settlement_at,
    decreases n,
{
    reveal(accumulation);
    if n > 0 {
        intrinsic_success_is_valid(legs, terms, spot, n - 1);
    }
}

proof fn only_overflow(legs: Seq<PayoffLeg>, terms: PayoffTerms, spot: Price, n: int)
    requires
        0 <= n <= legs.len(),
        spot >= 0,
        forall|i: int|
            0 <= i < n ==> leg_valid(#[trigger] legs[i]) && legs[i].settlement_at
                == legs[0].settlement_at,
    ensures
        accumulation(legs, terms, spot, Values::Intrinsic, n).is_ok() || accumulation(
            legs,
            terms,
            spot,
            Values::Intrinsic,
            n,
        ) == Err(PayoffError::Overflow),
    decreases n,
{
    reveal(accumulation);
    if n > 0 {
        only_overflow(legs, terms, spot, n - 1);
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Sample<'a> {
    pub spot: Price,
    pub values: &'a [Price],
}

pub open spec fn sample_at(legs: Seq<PayoffLeg>, terms: PayoffTerms, sample: Sample) -> Result<
    CurvePoint,
    PayoffError,
> {
    match payoff_spec(legs, terms, sample.spot, Values::Quantized(sample.values)) {
        Ok(pnl) => Ok(CurvePoint { spot: sample.spot, pnl }),
        Err(e) => Err(e),
    }
}

pub open spec fn sample_error(
    legs: Seq<PayoffLeg>,
    terms: PayoffTerms,
    samples: Seq<Sample>,
    n: int,
) -> Option<PayoffError>
    decreases n,
{
    if n <= 0 {
        None
    } else if sample_error(legs, terms, samples, n - 1).is_some() {
        sample_error(legs, terms, samples, n - 1)
    } else if n > 1 && samples[n - 2].spot >= samples[n - 1].spot {
        Some(PayoffError::InvalidInput)
    } else {
        match sample_at(legs, terms, samples[n - 1]) {
            Ok(_) => None,
            Err(e) => Some(e),
        }
    }
}

proof fn propagate_sample_error(
    legs: Seq<PayoffLeg>,
    terms: PayoffTerms,
    samples: Seq<Sample>,
    i: int,
    n: int,
)
    requires
        0 <= i <= n,
        sample_error(legs, terms, samples, i).is_some(),
    ensures
        sample_error(legs, terms, samples, n) == sample_error(legs, terms, samples, i),
    decreases n - i,
{
    if n > i {
        propagate_sample_error(legs, terms, samples, i, n - 1);
    }
}

/// Aggregate pricing's nonnegative quantized prices on its ascending spot grid.
pub fn aggregate_samples(legs: &[PayoffLeg], terms: PayoffTerms, samples: &[Sample]) -> (r: Result<
    Vec<CurvePoint>,
    PayoffError,
>)
    ensures
        samples.len() == 0 ==> r == Err(PayoffError::InvalidInput),
        samples.len() > 0 ==> match sample_error(legs@, terms, samples@, samples.len() as int) {
            Some(error) => r == Err(error),
            None => r.is_ok(),
        },
        r.is_ok() ==> sorted_curve(r.unwrap()@) && r.unwrap()@.len() == samples.len() && (forall|
            i: int,
        |
            0 <= i < samples.len() ==> Ok(#[trigger] r.unwrap()@[i]) == sample_at(
                legs@,
                terms,
                samples@[i],
            )),
{
    let n = samples.len();
    if n == 0 {
        return Err(PayoffError::InvalidInput);
    }
    let mut points: Vec<CurvePoint> = Vec::new();
    let mut i = 0;
    while i < n
        invariant
            i <= n == samples.len(),
            points@.len() == i,
            sorted_curve(points@),
            sample_error(legs@, terms, samples@, i as int).is_none(),
            forall|j: int|
                0 <= j < i ==> Ok(#[trigger] points@[j]) == sample_at(legs@, terms, samples@[j]),
            forall|j: int| 0 <= j < i ==> #[trigger] points@[j].spot == samples@[j].spot,
        decreases n - i,
    {
        let sample = samples[i];
        if i > 0 && samples[i - 1].spot >= sample.spot {
            assert(sample_error(legs@, terms, samples@, i as int + 1) == Some(
                PayoffError::InvalidInput,
            ));
            proof {
                propagate_sample_error(legs@, terms, samples@, i as int + 1, n as int);
            }
            return Err(PayoffError::InvalidInput);
        }
        let pnl = match payoff_at(legs, terms, sample.spot, Values::Quantized(sample.values)) {
            Ok(pnl) => pnl,
            Err(error) => {
                assert(sample_error(legs@, terms, samples@, i as int + 1) == Some(error));
                proof {
                    propagate_sample_error(legs@, terms, samples@, i as int + 1, n as int);
                }
                return Err(error);
            },
        };
        points.push(CurvePoint { spot: sample.spot, pnl });
        i += 1;
    }
    Ok(points)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub struct RationalSpot {
    /// Numerator in fixed-point spot units. Fractions are kept exact.
    pub numerator: i128,
    pub denominator: i128,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub struct ZeroSpan {
    pub low: RationalSpot,
    /// Equal endpoints represent a point. None represents a flat zero tail.
    pub high: Option<RationalSpot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub struct ProfitBand {
    pub low: RationalSpot,
    pub high: Option<RationalSpot>,
    pub includes_low: bool,
    pub includes_high: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub enum PayoffBound {
    Finite(i128),
    Unbounded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayoffGeometry {
    pub max_profit: PayoffBound,
    pub max_loss: PayoffBound,
    pub breakevens: Vec<ZeroSpan>,
    pub profit_bands: Vec<ProfitBand>,
    pub tail: TailSlope,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub struct Segment {
    pub zero: Option<ZeroSpan>,
    pub profit: Option<ProfitBand>,
}

pub open spec fn abs_cash(x: i64) -> int {
    if x < 0 {
        -(x as int)
    } else {
        x as int
    }
}

fn magnitude(x: i64) -> (r: i128)
    ensures
        r == abs_cash(x),
        0 <= r <= 9_223_372_036_854_775_808int,
{
    if x < 0 {
        -(x as i128)
    } else {
        x as i128
    }
}

pub open spec fn coordinate(x: Price) -> RationalSpot {
    RationalSpot { numerator: x as i128, denominator: 1 }
}

fn spot_coordinate(x: Price) -> (r: RationalSpot)
    ensures
        r == coordinate(x),
{
    RationalSpot { numerator: x as i128, denominator: 1 }
}

pub open spec fn crossing(a: CurvePoint, b: CurvePoint) -> RationalSpot {
    RationalSpot {
        numerator: ((a.spot as int) * abs_cash(b.pnl) + (b.spot as int) * abs_cash(a.pnl)) as i128,
        denominator: (abs_cash(a.pnl) + abs_cash(b.pnl)) as i128,
    }
}

pub open spec fn tail_crossing(last: CurvePoint, num: i64, den: u32) -> RationalSpot {
    RationalSpot {
        numerator: ((last.spot as int) * abs_cash(num) + (den as int) * abs_cash(last.pnl)) as i128,
        denominator: abs_cash(num) as i128,
    }
}

fn spot_product(x: i64, y: i128) -> (r: i128)
    requires
        0 <= x,
        0 <= y <= 9_223_372_036_854_775_808int,
    ensures
        r == (x as int) * y,
        0 <= r <= 85_070_591_730_234_615_856_620_279_821_087_277_056int,
{
    assert(0 <= (x as int) * y <= 85_070_591_730_234_615_856_620_279_821_087_277_056int)
        by (nonlinear_arith)
        requires
            0 <= x <= 9_223_372_036_854_775_807int,
            0 <= y <= 9_223_372_036_854_775_808int,
    ;
    (x as i128) * y
}

fn segment_cross(a: CurvePoint, b: CurvePoint) -> (r: RationalSpot)
    requires
        0 <= a.spot < b.spot,
        a.pnl < 0 && b.pnl > 0 || a.pnl > 0 && b.pnl < 0,
    ensures
        r == crossing(a, b),
        r.denominator > 0,
{
    let x = magnitude(a.pnl);
    let y = magnitude(b.pnl);
    RationalSpot {
        numerator: spot_product(a.spot, y) + spot_product(b.spot, x),
        denominator: x + y,
    }
}

fn ray_cross(last: CurvePoint, num: i64, den: u32) -> (r: RationalSpot)
    requires
        last.spot >= 0,
        den > 0,
        num < 0 && last.pnl > 0 || num > 0 && last.pnl < 0,
    ensures
        r == tail_crossing(last, num, den),
        r.denominator > 0,
{
    let slope = magnitude(num);
    RationalSpot {
        numerator: spot_product(last.spot, slope) + spot_product(den as i64, magnitude(last.pnl)),
        denominator: slope,
    }
}

pub open spec fn zero_point(x: RationalSpot) -> ZeroSpan {
    ZeroSpan { low: x, high: Some(x) }
}

fn at_zero(x: RationalSpot) -> (r: ZeroSpan)
    ensures
        r == zero_point(x),
{
    ZeroSpan { low: x, high: Some(x) }
}

pub open spec fn profit(
    low: RationalSpot,
    high: Option<RationalSpot>,
    left: bool,
    right: bool,
) -> Option<ProfitBand> {
    Some(ProfitBand { low, high, includes_low: left, includes_high: right })
}

fn band(low: RationalSpot, high: Option<RationalSpot>, left: bool, right: bool) -> (r: Option<
    ProfitBand,
>)
    ensures
        r == profit(low, high, left, right),
{
    Some(ProfitBand { low, high, includes_low: left, includes_high: right })
}

pub open spec fn segment_spec(a: CurvePoint, b: CurvePoint) -> Segment {
    let left = coordinate(a.spot);
    let right = coordinate(b.spot);
    if a.pnl == 0 && b.pnl == 0 {
        Segment { zero: Some(ZeroSpan { low: left, high: Some(right) }), profit: None }
    } else if a.pnl == 0 {
        Segment {
            zero: Some(zero_point(left)),
            profit: if b.pnl > 0 {
                profit(left, Some(right), false, true)
            } else {
                None
            },
        }
    } else if b.pnl == 0 {
        Segment {
            zero: Some(zero_point(right)),
            profit: if a.pnl > 0 {
                profit(left, Some(right), true, false)
            } else {
                None
            },
        }
    } else if a.pnl > 0 && b.pnl > 0 {
        Segment { zero: None, profit: profit(left, Some(right), true, true) }
    } else if a.pnl < 0 && b.pnl < 0 {
        Segment { zero: None, profit: None }
    } else {
        let root = crossing(a, b);
        Segment {
            zero: Some(zero_point(root)),
            profit: if a.pnl > 0 {
                profit(left, Some(root), true, false)
            } else {
                profit(root, Some(right), false, true)
            },
        }
    }
}

fn segment(a: CurvePoint, b: CurvePoint) -> (r: Segment)
    requires
        0 <= a.spot < b.spot,
    ensures
        r == segment_spec(a, b),
{
    let left = spot_coordinate(a.spot);
    let right = spot_coordinate(b.spot);
    if a.pnl == 0 && b.pnl == 0 {
        Segment { zero: Some(ZeroSpan { low: left, high: Some(right) }), profit: None }
    } else if a.pnl == 0 {
        Segment {
            zero: Some(at_zero(left)),
            profit: if b.pnl > 0 {
                band(left, Some(right), false, true)
            } else {
                None
            },
        }
    } else if b.pnl == 0 {
        Segment {
            zero: Some(at_zero(right)),
            profit: if a.pnl > 0 {
                band(left, Some(right), true, false)
            } else {
                None
            },
        }
    } else if a.pnl > 0 && b.pnl > 0 {
        Segment { zero: None, profit: band(left, Some(right), true, true) }
    } else if a.pnl < 0 && b.pnl < 0 {
        Segment { zero: None, profit: None }
    } else {
        let root = segment_cross(a, b);
        Segment {
            zero: Some(at_zero(root)),
            profit: if a.pnl > 0 {
                band(left, Some(root), true, false)
            } else {
                band(root, Some(right), false, true)
            },
        }
    }
}

pub open spec fn ray_spec(last: CurvePoint, tail: TailSlope) -> Segment {
    let here = coordinate(last.spot);
    match tail {
        TailSlope::Indeterminate => Segment {
            zero: if last.pnl == 0 {
                Some(zero_point(here))
            } else {
                None
            },
            profit: if last.pnl > 0 {
                profit(here, Some(here), true, true)
            } else {
                None
            },
        },
        TailSlope::Known { numerator, denominator } => {
            if last.pnl == 0 {
                Segment {
                    zero: Some(
                        if numerator == 0 {
                            ZeroSpan { low: here, high: None }
                        } else {
                            zero_point(here)
                        },
                    ),
                    profit: if numerator > 0 {
                        profit(here, None, false, false)
                    } else {
                        None
                    },
                }
            } else if last.pnl > 0 && numerator < 0 {
                let root = tail_crossing(last, numerator, denominator);
                Segment {
                    zero: Some(zero_point(root)),
                    profit: profit(here, Some(root), true, false),
                }
            } else if last.pnl < 0 && numerator > 0 {
                let root = tail_crossing(last, numerator, denominator);
                Segment { zero: Some(zero_point(root)), profit: profit(root, None, false, false) }
            } else {
                Segment {
                    zero: None,
                    profit: if last.pnl > 0 {
                        profit(here, None, true, false)
                    } else {
                        None
                    },
                }
            }
        },
    }
}

fn ray(last: CurvePoint, tail: TailSlope) -> (r: Segment)
    requires
        last.spot >= 0,
        tail_valid(tail),
    ensures
        r == ray_spec(last, tail),
{
    let here = spot_coordinate(last.spot);
    match tail {
        TailSlope::Indeterminate => Segment {
            zero: if last.pnl == 0 {
                Some(at_zero(here))
            } else {
                None
            },
            profit: if last.pnl > 0 {
                band(here, Some(here), true, true)
            } else {
                None
            },
        },
        TailSlope::Known { numerator, denominator } => {
            if last.pnl == 0 {
                Segment {
                    zero: Some(
                        if numerator == 0 {
                            ZeroSpan { low: here, high: None }
                        } else {
                            at_zero(here)
                        },
                    ),
                    profit: if numerator > 0 {
                        band(here, None, false, false)
                    } else {
                        None
                    },
                }
            } else if last.pnl > 0 && numerator < 0 {
                let root = ray_cross(last, numerator, denominator);
                Segment { zero: Some(at_zero(root)), profit: band(here, Some(root), true, false) }
            } else if last.pnl < 0 && numerator > 0 {
                let root = ray_cross(last, numerator, denominator);
                Segment { zero: Some(at_zero(root)), profit: band(root, None, false, false) }
            } else {
                Segment {
                    zero: None,
                    profit: if last.pnl > 0 {
                        band(here, None, true, false)
                    } else {
                        None
                    },
                }
            }
        },
    }
}

pub open spec fn add_zero(spans: Seq<ZeroSpan>, entry: Option<ZeroSpan>) -> Seq<ZeroSpan> {
    match entry {
        None => spans,
        Some(next) if spans.len() > 0 && spans.last().high == Some(
            next.low,
        ) => spans.drop_last().push(ZeroSpan { low: spans.last().low, high: next.high }),
        Some(next) => spans.push(next),
    }
}

fn append_zero(mut spans: Vec<ZeroSpan>, entry: Option<ZeroSpan>) -> (r: Vec<ZeroSpan>)
    ensures
        r@ =~= add_zero(spans@, entry),
{
    if let Some(mut next) = entry {
        let n = spans.len();
        if n > 0 && spans[n - 1].high == Some(next.low) {
            next.low = spans[n - 1].low;
            spans.pop();
        }
        spans.push(next);
    }
    spans
}

pub open spec fn add_profit(bands: Seq<ProfitBand>, entry: Option<ProfitBand>) -> Seq<ProfitBand> {
    match entry {
        None => bands,
        Some(next) if bands.len() > 0 && bands.last().high == Some(next.low) && (
        bands.last().includes_high || next.includes_low) => bands.drop_last().push(
            ProfitBand {
                low: bands.last().low,
                high: next.high,
                includes_low: bands.last().includes_low,
                includes_high: next.includes_high,
            },
        ),
        Some(next) => bands.push(next),
    }
}

fn append_profit(mut bands: Vec<ProfitBand>, entry: Option<ProfitBand>) -> (r: Vec<ProfitBand>)
    ensures
        r@ =~= add_profit(bands@, entry),
{
    if let Some(mut next) = entry {
        let n = bands.len();
        if n > 0 && bands[n - 1].high == Some(next.low) && (bands[n - 1].includes_high
            || next.includes_low) {
            next.low = bands[n - 1].low;
            next.includes_low = bands[n - 1].includes_low;
            bands.pop();
        }
        bands.push(next);
    }
    bands
}

#[verifier::opaque]
pub open spec fn prefix_zones(nodes: Seq<CurvePoint>, n: int) -> (Seq<ZeroSpan>, Seq<ProfitBand>)
    decreases n,
{
    if n <= 1 {
        (Seq::empty(), Seq::empty())
    } else {
        let (zeros, bands) = prefix_zones(nodes, n - 1);
        let edge = segment_spec(nodes[n - 2], nodes[n - 1]);
        (add_zero(zeros, edge.zero), add_profit(bands, edge.profit))
    }
}

pub open spec fn tail_valid(tail: TailSlope) -> bool {
    match tail {
        TailSlope::Known { denominator, .. } => denominator > 0,
        _ => true,
    }
}

pub open spec fn tail_sign(tail: TailSlope, positive: bool) -> bool {
    match tail {
        TailSlope::Known { numerator, .. } => if positive {
            numerator > 0
        } else {
            numerator < 0
        },
        _ => false,
    }
}

pub open spec fn loss_bound(min: Cash, tail: TailSlope) -> PayoffBound {
    if tail_sign(tail, false) {
        PayoffBound::Unbounded
    } else {
        PayoffBound::Finite(
            abs_cash(
                if min < 0 {
                    min
                } else {
                    0
                },
            ) as i128,
        )
    }
}

pub open spec fn profit_bound(max: Cash, tail: TailSlope) -> PayoffBound {
    if tail_sign(tail, true) {
        PayoffBound::Unbounded
    } else {
        PayoffBound::Finite(max as i128)
    }
}

pub open spec fn extrema(nodes: Seq<CurvePoint>, n: int, min: Cash, max: Cash) -> bool {
    (exists|i: int| 0 <= i < n && #[trigger] nodes[i].pnl == min) && (exists|i: int|
        0 <= i < n && #[trigger] nodes[i].pnl == max) && (forall|i: int|
        0 <= i < n ==> min <= #[trigger] nodes[i].pnl <= max)
}

pub open spec fn sorted_prefix(nodes: Seq<CurvePoint>, end: int) -> bool {
    forall|i: int|
        0 <= i < end ==> #[trigger] nodes[i].spot >= 0 && (i > 0 ==> nodes[i - 1].spot
            < nodes[i].spot)
}

proof fn extend_sorted_prefix(nodes: Seq<CurvePoint>, i: int)
    requires
        0 <= i < nodes.len(),
        sorted_prefix(nodes, i),
        nodes[i].spot >= 0,
        i > 0 ==> nodes[i - 1].spot < nodes[i].spot,
    ensures
        sorted_prefix(nodes, i + 1),
{
    assert forall|j: int| 0 <= j < i + 1 implies #[trigger] nodes[j].spot >= 0 && (j > 0 ==> nodes[j
        - 1].spot < nodes[j].spot) by {
        if j < i {
            assert(nodes[j].spot >= 0);
        }
    };
}

proof fn reject_unsorted_curve(nodes: Seq<CurvePoint>, i: int)
    requires
        0 <= i < nodes.len(),
        nodes[i].spot < 0 || (i > 0 && nodes[i - 1].spot >= nodes[i].spot),
    ensures
        !sorted_curve(nodes),
{
    if sorted_curve(nodes) {
        assert(nodes[i].spot >= 0 && (i > 0 ==> nodes[i - 1].spot < nodes[i].spot));
    }
}

fn valid_curve(nodes: &[CurvePoint]) -> (r: bool)
    ensures
        r == (nodes.len() > 0 && sorted_curve(nodes@)),
{
    if nodes.is_empty() {
        return false;
    }
    if nodes[0].spot < 0 {
        proof {
            reject_unsorted_curve(nodes@, 0);
        }
        return false;
    }
    proof {
        extend_sorted_prefix(nodes@, 0);
    }
    let mut i = 1;
    while i < nodes.len()
        invariant
            1 <= i <= nodes.len(),
            sorted_prefix(nodes@, i as int),
        decreases nodes.len() - i,
    {
        if nodes[i - 1].spot >= nodes[i].spot {
            proof {
                reject_unsorted_curve(nodes@, i as int);
            }
            return false;
        }
        proof {
            assert(nodes@[i as int - 1].spot >= 0);
            extend_sorted_prefix(nodes@, i as int);
        }
        i += 1;
    }
    true
}

fn extreme_values(nodes: &[CurvePoint]) -> (r: (Cash, Cash))
    requires
        nodes.len() > 0,
    ensures
        extrema(nodes@, nodes.len() as int, r.0, r.1),
{
    let mut min = nodes[0].pnl;
    let mut max = min;
    let mut i = 1;
    while i < nodes.len()
        invariant
            1 <= i <= nodes.len(),
            extrema(nodes@, i as int, min, max),
        decreases nodes.len() - i,
    {
        let pnl = nodes[i].pnl;
        if pnl < min {
            min = pnl;
        }
        if pnl > max {
            max = pnl;
        }
        i += 1;
    }
    (min, max)
}

proof fn zone_base(nodes: Seq<CurvePoint>)
    ensures
        prefix_zones(nodes, 1) == (Seq::<ZeroSpan>::empty(), Seq::<ProfitBand>::empty()),
{
    reveal(prefix_zones);
}

proof fn zone_step(nodes: Seq<CurvePoint>, i: int, edge: Segment)
    requires
        i >= 1,
        edge == segment_spec(nodes[i - 1], nodes[i]),
    ensures
        prefix_zones(nodes, i + 1).0 == add_zero(prefix_zones(nodes, i).0, edge.zero),
        prefix_zones(nodes, i + 1).1 == add_profit(prefix_zones(nodes, i).1, edge.profit),
{
    reveal(prefix_zones);
}

fn curve_zones(nodes: &[CurvePoint], tail: TailSlope) -> (r: (Vec<ZeroSpan>, Vec<ProfitBand>))
    requires
        nodes.len() > 0,
        sorted_curve(nodes@),
        tail_valid(tail),
    ensures
        r.0@ =~= add_zero(
            prefix_zones(nodes@, nodes.len() as int).0,
            ray_spec(nodes@.last(), tail).zero,
        ),
        r.1@ =~= add_profit(
            prefix_zones(nodes@, nodes.len() as int).1,
            ray_spec(nodes@.last(), tail).profit,
        ),
{
    let mut zeros: Vec<ZeroSpan> = Vec::new();
    let mut bands: Vec<ProfitBand> = Vec::new();
    proof {
        zone_base(nodes@);
    }
    let mut i = 1;
    while i < nodes.len()
        invariant
            1 <= i <= nodes.len(),
            sorted_curve(nodes@),
            zeros@ =~= prefix_zones(nodes@, i as int).0,
            bands@ =~= prefix_zones(nodes@, i as int).1,
        decreases nodes.len() - i,
    {
        let a = nodes[i - 1];
        let b = nodes[i];
        let edge = segment(a, b);
        proof {
            zone_step(nodes@, i as int, edge);
        }
        zeros = append_zero(zeros, edge.zero);
        bands = append_profit(bands, edge.profit);
        i += 1;
    }
    let right = ray(nodes[i - 1], tail);
    (append_zero(zeros, right.zero), append_profit(bands, right.profit))
}

/// Derive the exact geometry of the node segments and the supplied upper ray.
/// With an indeterminate ray, extrema and bands cover the sampled window.
pub fn curve_geometry(nodes: &[CurvePoint], tail: TailSlope) -> (r: Result<
    PayoffGeometry,
    PayoffError,
>)
    ensures
        r.is_ok() == (nodes.len() > 0 && sorted_curve(nodes@) && tail_valid(tail)),
        r.is_err() ==> r == Err(PayoffError::InvalidInput),
        r.is_ok() ==> {
            let geometry = r.unwrap();
            let (zeros, bands) = prefix_zones(nodes@, nodes.len() as int);
            let ray = ray_spec(nodes@.last(), tail);
            &&& geometry.tail == tail
            &&& geometry.breakevens@ =~= add_zero(zeros, ray.zero)
            &&& geometry.profit_bands@ =~= add_profit(bands, ray.profit)
            &&& geometry_signs(nodes@, geometry)
            &&& is_exact_bound(nodes@, tail, true, geometry.max_profit)
            &&& is_exact_bound(nodes@, tail, false, geometry.max_loss)
            &&& exists|minimum: Cash, maximum: Cash| #[trigger]
                extrema(nodes@, nodes.len() as int, minimum, maximum) && geometry.max_profit
                    == profit_bound(maximum, tail) && geometry.max_loss == loss_bound(minimum, tail)
        },
{
    if !valid_curve(nodes) || matches!(tail, TailSlope::Known { denominator: 0, .. }) {
        return Err(PayoffError::InvalidInput);
    }
    let (min, max) = extreme_values(nodes);
    let (breakevens, profit_bands) = curve_zones(nodes, tail);
    let (up, down) = match tail {
        TailSlope::Known { numerator, .. } => (numerator > 0, numerator < 0),
        TailSlope::Indeterminate => (false, false),
    };
    let max_profit = if up {
        PayoffBound::Unbounded
    } else {
        PayoffBound::Finite(max as i128)
    };
    let max_loss = if down {
        PayoffBound::Unbounded
    } else {
        PayoffBound::Finite(
            if min < 0 {
                -(min as i128)
            } else {
                0
            },
        )
    };
    assert(max_profit == profit_bound(max, tail) && max_loss == loss_bound(min, tail));
    assert(exists|minimum: Cash, maximum: Cash| #[trigger]
        extrema(nodes@, nodes.len() as int, minimum, maximum) && max_profit == profit_bound(
            maximum,
            tail,
        ) && max_loss == loss_bound(minimum, tail));
    let geometry = PayoffGeometry { max_profit, max_loss, breakevens, profit_bands, tail };
    proof {
        prove_geometry_signs(nodes@, geometry);
        prove_geometry_bounds(nodes@, tail, min, max);
    }
    Ok(geometry)
}

} // verus!
