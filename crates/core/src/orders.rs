use crate::same_root;
#[cfg(verus_keep_ghost)]
use crate::symbols::{same_root_spec, symbol_eq, valid_date, valid_root};
use crate::{Date, OptionSymbol, Price, Right};
use vstd::prelude::*;

verus! {

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub enum Instruction {
    BuyToOpen,
    SellToOpen,
    BuyToClose,
    SellToClose,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub enum PriceEffect {
    Debit,
    Credit,
    Even,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub enum OrderType {
    Limit,
    NetDebit,
    NetCredit,
    NetZero,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub enum Strategy {
    Single,
    Vertical,
    Calendar,
    Diagonal,
    Straddle,
    Strangle,
    DoubleDiagonal,
    IronCondor,
    UnbalancedIronCondor,
    Butterfly,
    UnbalancedButterfly,
    Condor,
    UnbalancedCondor,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub struct OrderLeg {
    pub symbol: OptionSymbol,
    /// Original execution quantity in contracts.
    pub quantity: u32,
    pub instruction: Instruction,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedOrder {
    pub strategy: Strategy,
    pub units: u32,
    /// Per-unit legs, in input order. The original quantities are used on the wire.
    pub unit_legs: Vec<OrderLeg>,
    pub order_type: OrderType,
    pub limit: Price,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub enum OrderError {
    LegCount,
    InvalidLeg,
    DuplicateLeg,
    InvalidLimit,
    InvalidTick,
    Overflow,
}

pub open spec fn buy_spec(instruction: Instruction) -> bool {
    instruction == Instruction::BuyToOpen || instruction == Instruction::BuyToClose
}

pub fn is_buy(instruction: Instruction) -> (r: bool)
    ensures
        r == buy_spec(instruction),
{
    instruction == Instruction::BuyToOpen || instruction == Instruction::BuyToClose
}

pub open spec fn valid_leg(leg: OrderLeg) -> bool {
    leg.quantity > 0 && valid_root(leg.symbol.root@) && valid_date(leg.symbol.date) && 2000
        <= leg.symbol.date.year <= 2099 && 0 < leg.symbol.strike <= 999_999_990 && leg.symbol.strike
        % 10 == 0
}

fn check_leg(leg: OrderLeg) -> (r: bool)
    ensures
        r == valid_leg(leg),
{
    leg.quantity > 0 && leg.symbol.strike > 0 && leg.symbol.strike % 10 == 0 && crate::format_osi(
        leg.symbol,
    ).is_ok()
}

fn same_symbol(a: OptionSymbol, b: OptionSymbol) -> (r: bool)
    ensures
        r == symbol_eq(a, b),
{
    same_root(a.root, b.root) && a.date == b.date && a.right == b.right && a.strike == b.strike
}

pub open spec fn gcd_spec(a: nat, b: nat) -> nat
    decreases b,
{
    if b == 0 {
        a
    } else {
        gcd_spec(b, a % b)
    }
}

fn gcd(mut a: u32, mut b: u32) -> (r: u32)
    ensures
        r == gcd_spec(a as nat, b as nat),
        r > 0 <==> a > 0 || b > 0,
{
    let ghost target = gcd_spec(a as nat, b as nat);
    let ghost nonzero = a > 0 || b > 0;
    while b != 0
        invariant
            gcd_spec(a as nat, b as nat) == target,
            nonzero == (a > 0 || b > 0),
        decreases b,
    {
        let remainder = a % b;
        a = b;
        b = remainder;
    }
    a
}

pub open spec fn units_spec(legs: Seq<OrderLeg>) -> nat
    decreases legs.len(),
{
    if legs.len() == 0 {
        0
    } else {
        gcd_spec(units_spec(legs.drop_last()), legs.last().quantity as nat)
    }
}

pub open spec fn divides(divisor: int, quantity: int) -> bool {
    divisor > 0 && quantity % divisor == 0
}

pub open spec fn common_divisor(legs: Seq<OrderLeg>, divisor: int) -> bool {
    divisor > 0 && forall|j: int|
        0 <= j < legs.len() ==> divides(divisor, #[trigger] legs[j].quantity as int)
}

proof fn gcd_divisors(a: nat, b: nat, divisor: int)
    requires
        divisor > 0,
    ensures
        divides(divisor, gcd_spec(a, b) as int) <==> divides(divisor, a as int) && divides(
            divisor,
            b as int,
        ),
    decreases b,
{
    use vstd::arithmetic::div_mod::{lemma_fundamental_div_mod, lemma_mod_multiples_vanish};
    lemma_mod_multiples_vanish(0, 0, divisor);
    if b > 0 {
        gcd_divisors(b, a % b, divisor);
        if divides(divisor, b as int) {
            let ai = a as int;
            let bi = b as int;
            let remainder = ai % bi;
            let quotient = ai / bi;
            let factor = bi / divisor;
            lemma_fundamental_div_mod(ai, bi);
            lemma_fundamental_div_mod(bi, divisor);
            assert(ai == divisor * (factor * quotient) + remainder) by (nonlinear_arith)
                requires
                    ai == bi * quotient + remainder,
                    bi == divisor * factor,
            ;
            lemma_mod_multiples_vanish(factor * quotient, remainder, divisor);
        }
    }
}

proof fn units_divisors(legs: Seq<OrderLeg>, divisor: int)
    requires
        divisor > 0,
    ensures
        divides(divisor, units_spec(legs) as int) <==> common_divisor(legs, divisor),
    decreases legs.len(),
{
    if legs.len() == 0 {
        vstd::arithmetic::div_mod::lemma_small_mod(0, divisor as nat);
    } else {
        units_divisors(legs.drop_last(), divisor);
        gcd_divisors(units_spec(legs.drop_last()), legs.last().quantity as nat, divisor);
        if common_divisor(legs, divisor) {
            assert(common_divisor(legs.drop_last(), divisor));
            assert(divides(divisor, legs.last().quantity as int));
        } else if common_divisor(legs.drop_last(), divisor) && divides(
            divisor,
            legs.last().quantity as int,
        ) {
            assert forall|j: int| 0 <= j < legs.len() implies divides(
                divisor,
                #[trigger] legs[j].quantity as int,
            ) by {
                if j + 1 < legs.len() {
                    assert(legs[j] == legs.drop_last()[j]);
                }
            }
        }
    }
}

pub open spec fn greatest_units(legs: Seq<OrderLeg>, units: int) -> bool {
    common_divisor(legs, units) && forall|d: int| #[trigger] common_divisor(legs, d) ==> d <= units
}

proof fn units_are_greatest(legs: Seq<OrderLeg>, units: int)
    requires
        units > 0,
        units == units_spec(legs) as int,
    ensures
        greatest_units(legs, units),
{
    use vstd::arithmetic::div_mod::{lemma_fundamental_div_mod, lemma_mod_multiples_vanish};
    lemma_mod_multiples_vanish(1, 0, units);
    vstd::arithmetic::div_mod::lemma_small_mod(0, units as nat);
    units_divisors(legs, units);
    assert forall|d: int| #[trigger] common_divisor(legs, d) implies d <= units by {
        units_divisors(legs, d);
        if units < d {
            vstd::arithmetic::div_mod::lemma_small_mod(units as nat, d as nat);
        }
    }
}

pub open spec fn date_code(date: Date) -> int {
    date.year * 65_536 + date.month * 256 + date.day
}

fn sortable_date(date: Date) -> (key: u32)
    ensures
        key == date_code(date),
{
    date.year as u32 * 65_536 + date.month as u32 * 256 + date.day as u32
}

pub open spec fn before(a: OrderLeg, b: OrderLeg) -> bool {
    date_code(a.symbol.date) < date_code(b.symbol.date) || (date_code(a.symbol.date) == date_code(
        b.symbol.date,
    ) && (a.symbol.right == Right::Put && b.symbol.right == Right::Call || a.symbol.right
        == b.symbol.right && a.symbol.strike <= b.symbol.strike))
}

pub open spec fn pair_spec(a: OrderLeg, b: OrderLeg) -> (OrderLeg, OrderLeg) {
    if before(a, b) {
        (a, b)
    } else {
        (b, a)
    }
}

pub open spec fn two_leg_shape(strategy: Strategy, a: OrderLeg, b: OrderLeg) -> bool {
    let same_date = a.symbol.date == b.symbol.date;
    let same_strike = a.symbol.strike == b.symbol.strike;
    let same_right = a.symbol.right == b.symbol.right;
    let same_side = buy_spec(a.instruction) == buy_spec(b.instruction);
    a.quantity == b.quantity && match strategy {
        Strategy::Vertical => same_right && !same_side && same_date && !same_strike,
        Strategy::Calendar => same_right && !same_side && !same_date && same_strike,
        Strategy::Diagonal => same_right && !same_side && !same_date && !same_strike,
        Strategy::Straddle => !same_right && same_side && same_date && same_strike,
        Strategy::Strangle => !same_right && same_side && same_date && !same_strike,
        _ => false,
    }
}

pub open spec fn shape_candidate(
    strategy: Strategy,
    count: int,
    a: OrderLeg,
    b: OrderLeg,
    c: OrderLeg,
    d: OrderLeg,
) -> bool {
    let coherent = same_root_spec(a.symbol.root, b.symbol.root) && (count >= 3 ==> same_root_spec(
        a.symbol.root,
        c.symbol.root,
    )) && (count >= 4 ==> same_root_spec(a.symbol.root, d.symbol.root));
    let outer_side = buy_spec(a.instruction);
    let middle_side = buy_spec(b.instruction);
    let fly = a.symbol.date == c.symbol.date && a.symbol.right == c.symbol.right && a.symbol.strike
        < b.symbol.strike < c.symbol.strike && outer_side == buy_spec(c.instruction) && outer_side
        != middle_side && b.quantity as int == a.quantity + c.quantity;
    let quad = a.symbol.date == d.symbol.date && outer_side == buy_spec(d.instruction)
        && middle_side == buy_spec(c.instruction) && outer_side != middle_side && a.symbol.strike
        < b.symbol.strike < c.symbol.strike < d.symbol.strike && a.quantity == b.quantity
        && c.quantity == d.quantity;
    let iron = a.symbol.right == Right::Put && b.symbol.right == Right::Put && c.symbol.right
        == Right::Call && d.symbol.right == Right::Call;
    let balanced = a.quantity == d.quantity;
    match strategy {
        Strategy::Single => count == 1,
        Strategy::Vertical
        | Strategy::Calendar
        | Strategy::Diagonal
        | Strategy::Straddle
        | Strategy::Strangle => count == 2 && coherent && two_leg_shape(strategy, a, b),
        Strategy::Butterfly => count == 3 && coherent && fly && a.quantity == c.quantity,
        Strategy::UnbalancedButterfly => count == 3 && coherent && fly && a.quantity != c.quantity,
        Strategy::IronCondor => count == 4 && coherent && quad && iron && balanced,
        Strategy::UnbalancedIronCondor => count == 4 && coherent && quad && iron && !balanced,
        Strategy::Condor => count == 4 && coherent && quad && a.symbol.right == d.symbol.right
            && balanced,
        Strategy::UnbalancedCondor => count == 4 && coherent && quad && a.symbol.right
            == d.symbol.right && !balanced,
        Strategy::DoubleDiagonal => count == 4 && coherent && a.symbol.date == b.symbol.date
            && c.symbol.date == d.symbol.date && a.symbol.date != c.symbol.date && a.symbol.right
            == Right::Put && b.symbol.right == Right::Call && c.symbol.right == Right::Put
            && d.symbol.right == Right::Call && outer_side == middle_side && buy_spec(c.instruction)
            == buy_spec(d.instruction) && outer_side != buy_spec(c.instruction) && a.quantity
            == b.quantity && b.quantity == c.quantity && c.quantity == d.quantity,
        Strategy::Custom => false,
    }
}

pub open spec fn shape_matches(
    strategy: Strategy,
    count: int,
    a: OrderLeg,
    b: OrderLeg,
    c: OrderLeg,
    d: OrderLeg,
) -> bool {
    if strategy == Strategy::Custom {
        forall|other: Strategy| !#[trigger] shape_candidate(other, count, a, b, c, d)
    } else {
        shape_candidate(strategy, count, a, b, c, d)
    }
}

proof fn candidate_is_shape(
    strategy: Strategy,
    count: int,
    a: OrderLeg,
    b: OrderLeg,
    c: OrderLeg,
    d: OrderLeg,
)
    requires
        1 <= count <= 4,
        strategy != Strategy::Custom,
    ensures
        shape_candidate(strategy, count, a, b, c, d) <==> shape_spec(count, a, b, c, d) == strategy,
{
    match strategy {
        Strategy::Custom => {},
        Strategy::Single => {},
        Strategy::Vertical
        | Strategy::Calendar
        | Strategy::Diagonal
        | Strategy::Straddle
        | Strategy::Strangle => {},
        Strategy::Butterfly | Strategy::UnbalancedButterfly => {},
        Strategy::DoubleDiagonal => {},
        Strategy::IronCondor
        | Strategy::UnbalancedIronCondor
        | Strategy::Condor
        | Strategy::UnbalancedCondor => {},
    }
}

proof fn shape_matches_spec(count: int, a: OrderLeg, b: OrderLeg, c: OrderLeg, d: OrderLeg)
    requires
        1 <= count <= 4,
    ensures
        shape_matches(shape_spec(count, a, b, c, d), count, a, b, c, d),
{
    let strategy = shape_spec(count, a, b, c, d);
    if strategy == Strategy::Custom {
        assert forall|other: Strategy| !#[trigger] shape_candidate(other, count, a, b, c, d) by {
            if other != Strategy::Custom {
                candidate_is_shape(other, count, a, b, c, d);
            }
        }
    } else {
        candidate_is_shape(strategy, count, a, b, c, d);
    }
}

fn sort_pair(a: OrderLeg, b: OrderLeg) -> (pair: (OrderLeg, OrderLeg))
    ensures
        pair == pair_spec(a, b),
{
    let d = sortable_date(a.symbol.date);
    let e = sortable_date(b.symbol.date);
    if d < e || (d == e && (a.symbol.right == Right::Put && b.symbol.right == Right::Call
        || a.symbol.right == b.symbol.right && a.symbol.strike <= b.symbol.strike)) {
        (a, b)
    } else {
        (b, a)
    }
}

pub open spec fn shape_spec(
    count: int,
    a: OrderLeg,
    b: OrderLeg,
    c: OrderLeg,
    d: OrderLeg,
) -> Strategy {
    let ab = same_root_spec(a.symbol.root, b.symbol.root);
    let ac = same_root_spec(a.symbol.root, c.symbol.root);
    let ad = same_root_spec(a.symbol.root, d.symbol.root);
    let a_buy = buy_spec(a.instruction);
    let b_buy = buy_spec(b.instruction);
    let c_buy = buy_spec(c.instruction);
    let d_buy = buy_spec(d.instruction);
    if count == 1 {
        Strategy::Single
    } else if !ab {
        Strategy::Custom
    } else if count == 2 {
        if a.quantity != b.quantity {
            Strategy::Custom
        } else if a.symbol.right == b.symbol.right && a_buy != b_buy {
            if a.symbol.date == b.symbol.date && a.symbol.strike != b.symbol.strike {
                Strategy::Vertical
            } else if a.symbol.date != b.symbol.date {
                if a.symbol.strike == b.symbol.strike {
                    Strategy::Calendar
                } else {
                    Strategy::Diagonal
                }
            } else {
                Strategy::Custom
            }
        } else if a.symbol.right != b.symbol.right && a_buy == b_buy && a.symbol.date
            == b.symbol.date {
            if a.symbol.strike == b.symbol.strike {
                Strategy::Straddle
            } else {
                Strategy::Strangle
            }
        } else {
            Strategy::Custom
        }
    } else if !ac {
        Strategy::Custom
    } else if count == 3 {
        if a.symbol.date == c.symbol.date && a.symbol.right == c.symbol.right && a.symbol.strike
            < b.symbol.strike && b.symbol.strike < c.symbol.strike && a_buy == c_buy && a_buy
            != b_buy && (b.quantity as int) == a.quantity + c.quantity {
            if a.quantity == c.quantity {
                Strategy::Butterfly
            } else {
                Strategy::UnbalancedButterfly
            }
        } else {
            Strategy::Custom
        }
    } else if !ad {
        Strategy::Custom
    } else if a.symbol.date == b.symbol.date && c.symbol.date == d.symbol.date && a.symbol.date
        != c.symbol.date && a.symbol.right == Right::Put && b.symbol.right == Right::Call
        && c.symbol.right == Right::Put && d.symbol.right == Right::Call && a_buy == b_buy && c_buy
        == d_buy && a_buy != c_buy && a.quantity == b.quantity && b.quantity == c.quantity
        && c.quantity == d.quantity {
        Strategy::DoubleDiagonal
    } else if a.symbol.date != d.symbol.date || a_buy != d_buy || b_buy != c_buy || a_buy == b_buy
        || a.symbol.strike >= b.symbol.strike || b.symbol.strike >= c.symbol.strike
        || c.symbol.strike >= d.symbol.strike || a.quantity != b.quantity || c.quantity
        != d.quantity {
        Strategy::Custom
    } else if a.symbol.right == Right::Put && b.symbol.right == Right::Put && c.symbol.right
        == Right::Call && d.symbol.right == Right::Call {
        if a.quantity == d.quantity {
            Strategy::IronCondor
        } else {
            Strategy::UnbalancedIronCondor
        }
    } else if a.symbol.right == d.symbol.right {
        if a.quantity == d.quantity {
            Strategy::Condor
        } else {
            Strategy::UnbalancedCondor
        }
    } else {
        Strategy::Custom
    }
}

fn shape(count: usize, a: OrderLeg, b: OrderLeg, c: OrderLeg, d: OrderLeg) -> (r: Strategy)
    ensures
        r == shape_spec(count as int, a, b, c, d),
{
    let a_buy = is_buy(a.instruction);
    if count == 1 {
        return Strategy::Single;
    }
    let b_buy = is_buy(b.instruction);
    if !same_root(a.symbol.root, b.symbol.root) {
        return Strategy::Custom;
    }
    if count == 2 {
        if a.quantity != b.quantity {
            return Strategy::Custom;
        }
        if a.symbol.right == b.symbol.right && a_buy != b_buy {
            if a.symbol.date == b.symbol.date && a.symbol.strike != b.symbol.strike {
                return Strategy::Vertical;
            }
            if a.symbol.date != b.symbol.date {
                return if a.symbol.strike == b.symbol.strike {
                    Strategy::Calendar
                } else {
                    Strategy::Diagonal
                };
            }
        }
        if a.symbol.right != b.symbol.right && a_buy == b_buy && a.symbol.date == b.symbol.date {
            return if a.symbol.strike == b.symbol.strike {
                Strategy::Straddle
            } else {
                Strategy::Strangle
            };
        }
        return Strategy::Custom;
    }
    let c_buy = is_buy(c.instruction);
    if !same_root(a.symbol.root, c.symbol.root) {
        return Strategy::Custom;
    }
    if count == 3 {
        if a.symbol.date == c.symbol.date && a.symbol.right == c.symbol.right && a.symbol.strike
            < b.symbol.strike && b.symbol.strike < c.symbol.strike && a_buy == c_buy && a_buy
            != b_buy && (b.quantity as u64) == (a.quantity as u64) + (c.quantity as u64) {
            return if a.quantity == c.quantity {
                Strategy::Butterfly
            } else {
                Strategy::UnbalancedButterfly
            };
        }
        return Strategy::Custom;
    }
    let d_buy = is_buy(d.instruction);
    if !same_root(a.symbol.root, d.symbol.root) {
        return Strategy::Custom;
    }
    if a.symbol.date == b.symbol.date && c.symbol.date == d.symbol.date && a.symbol.date
        != c.symbol.date && a.symbol.right == Right::Put && b.symbol.right == Right::Call
        && c.symbol.right == Right::Put && d.symbol.right == Right::Call && a_buy == b_buy && c_buy
        == d_buy && a_buy != c_buy && a.quantity == b.quantity && b.quantity == c.quantity
        && c.quantity == d.quantity {
        return Strategy::DoubleDiagonal;
    }
    if a.symbol.date != d.symbol.date || a_buy != d_buy || b_buy != c_buy || a_buy == b_buy
        || a.symbol.strike >= b.symbol.strike || b.symbol.strike >= c.symbol.strike
        || c.symbol.strike >= d.symbol.strike || a.quantity != b.quantity || c.quantity
        != d.quantity {
        return Strategy::Custom;
    }
    if a.symbol.right == Right::Put && b.symbol.right == Right::Put && c.symbol.right == Right::Call
        && d.symbol.right == Right::Call {
        return if a.quantity == d.quantity {
            Strategy::IronCondor
        } else {
            Strategy::UnbalancedIronCondor
        };
    }
    if a.symbol.right == d.symbol.right {
        return if a.quantity == d.quantity {
            Strategy::Condor
        } else {
            Strategy::UnbalancedCondor
        };
    }
    Strategy::Custom
}

#[verifier::opaque]
pub open spec fn canonical_legs(legs: Seq<OrderLeg>) -> Seq<OrderLeg> {
    let count = legs.len() as int;
    if count == 1 {
        legs
    } else {
        let (a, b) = pair_spec(legs[0], legs[1]);
        if count == 2 {
            Seq::empty().push(a).push(b)
        } else {
            let (b, c) = pair_spec(b, legs[2]);
            let (a, b) = pair_spec(a, b);
            if count == 3 {
                Seq::empty().push(a).push(b).push(c)
            } else {
                let (c, d) = pair_spec(c, legs[3]);
                let (b, c) = pair_spec(b, c);
                let (a, b) = pair_spec(a, b);
                Seq::empty().push(a).push(b).push(c).push(d)
            }
        }
    }
}

pub open spec fn sorted_legs(legs: Seq<OrderLeg>) -> bool {
    forall|i: int, j: int| 0 <= i <= j < legs.len() ==> #[trigger] before(legs[i], legs[j])
}

pub open spec fn sorted_shape(legs: Seq<OrderLeg>, strategy: Strategy) -> bool {
    let n = legs.len() as int;
    shape_matches(
        strategy,
        n,
        legs[0],
        legs[if n < 2 {
            0
        } else {
            1
        }],
        legs[if n < 3 {
            n - 1
        } else {
            2
        }],
        legs[n - 1],
    )
}

pub open spec fn strategy_spec(legs: Seq<OrderLeg>) -> Strategy {
    let ordered = canonical_legs(legs);
    let n = ordered.len() as int;
    shape_spec(
        n,
        ordered[0],
        ordered[if n < 2 {
            0
        } else {
            1
        }],
        ordered[if n < 3 {
            n - 1
        } else {
            2
        }],
        ordered[n - 1],
    )
}

pub open spec fn shape_of(legs: Seq<OrderLeg>, strategy: Strategy) -> bool {
    exists|ordered: Seq<OrderLeg>| #[trigger]
        sorted_legs(ordered) && ordered.len() == legs.len() && ordered.to_multiset()
            == legs.to_multiset() && sorted_shape(ordered, strategy)
}

proof fn sorted_pair_facts(a: OrderLeg, b: OrderLeg)
    ensures
        before(pair_spec(a, b).0, pair_spec(a, b).1),
        Seq::empty().push(pair_spec(a, b).0).push(pair_spec(a, b).1).to_multiset()
            == Seq::empty().push(a).push(b).to_multiset(),
{
    broadcast use vstd::seq_lib::to_multiset_build;
    broadcast use vstd::multiset::group_multiset_axioms;

    let sorted = pair_spec(a, b);
    assert(Seq::empty().push(sorted.0).push(sorted.1).to_multiset() =~= Seq::empty().push(a).push(
        b,
    ).to_multiset());
}

#[verifier::rlimit(15)]
proof fn canonical_sorted(legs: Seq<OrderLeg>)
    requires
        1 <= legs.len() <= 4,
    ensures
        sorted_legs(canonical_legs(legs)),
        canonical_legs(legs).len() == legs.len(),
{
    reveal(canonical_legs);
    let n = legs.len();
    if n > 1 {
        let (a, b) = pair_spec(legs[0], legs[1]);
        sorted_pair_facts(legs[0], legs[1]);
        if n > 2 {
            let (b0, c) = pair_spec(b, legs[2]);
            let (a0, b1) = pair_spec(a, b0);
            sorted_pair_facts(b, legs[2]);
            sorted_pair_facts(a, b0);
            assert(before(a0, c) && before(b1, c));
            if n == 4 {
                let (c0, d) = pair_spec(c, legs[3]);
                let (b2, c1) = pair_spec(b1, c0);
                let (a1, b3) = pair_spec(a0, b2);
                sorted_pair_facts(c, legs[3]);
                sorted_pair_facts(b1, c0);
                sorted_pair_facts(a0, b2);
                assert(before(a1, c1) && before(a1, d) && before(b3, c1) && before(b3, d) && before(
                    c1,
                    d,
                ));
            }
        }
    }
    let ordered = canonical_legs(legs);
    assert forall|i: int, j: int| 0 <= i <= j < ordered.len() implies #[trigger] before(
        ordered[i],
        ordered[j],
    ) by {};
}

proof fn sort_pair_in_bag(prefix: Seq<OrderLeg>, a: OrderLeg, b: OrderLeg, suffix: Seq<OrderLeg>)
    ensures
        (prefix.push(pair_spec(a, b).0).push(pair_spec(a, b).1) + suffix).to_multiset() == (
        prefix.push(a).push(b) + suffix).to_multiset(),
{
    use vstd::seq_lib::lemma_multiset_commutative;
    let (c, d) = pair_spec(a, b);
    let x = Seq::empty().push(a).push(b);
    let y = Seq::empty().push(c).push(d);
    sorted_pair_facts(a, b);
    assert(prefix + x =~= prefix.push(a).push(b));
    assert(prefix + y =~= prefix.push(c).push(d));
    lemma_multiset_commutative(prefix, x);
    lemma_multiset_commutative(prefix, y);
    lemma_multiset_commutative(prefix + x, suffix);
    lemma_multiset_commutative(prefix + y, suffix);
}

#[verifier::rlimit(15)]
proof fn canonical_bag(legs: Seq<OrderLeg>)
    requires
        1 <= legs.len() <= 4,
    ensures
        canonical_legs(legs).to_multiset() == legs.to_multiset(),
{
    reveal(canonical_legs);
    let empty = Seq::<OrderLeg>::empty();
    let n = legs.len() as int;
    if n >= 2 {
        let a = legs[0];
        let b = legs[1];
        let (a0, b0) = pair_spec(a, b);
        let rest = legs.subrange(2, n);
        assert(legs =~= empty.push(a).push(b) + rest);
        sort_pair_in_bag(empty, a, b, rest);
        if n == 2 {
            assert(rest =~= empty);
            assert(canonical_legs(legs) =~= empty.push(a0).push(b0) + rest);
        } else {
            let c = legs[2];
            let (b1, c0) = pair_spec(b0, c);
            let (a1, b2) = pair_spec(a0, b1);
            let last = legs.subrange(3, n);
            assert(empty.push(a0).push(b0) + rest =~= empty.push(a0).push(b0).push(c) + last);
            sort_pair_in_bag(empty.push(a0), b0, c, last);
            assert(empty.push(a0).push(b1).push(c0) + last =~= empty.push(a0).push(b1) + (
            empty.push(c0) + last));
            sort_pair_in_bag(empty, a0, b1, empty.push(c0) + last);
            let head = empty.push(a1).push(b2).push(c0);
            assert(head + last =~= empty.push(a1).push(b2) + (empty.push(c0) + last));
            if n == 3 {
                assert(last =~= empty);
                assert(canonical_legs(legs) =~= head + last);
            } else {
                let d = legs[3];
                let (c1, d0) = pair_spec(c0, d);
                let (b3, c2) = pair_spec(b2, c1);
                let (a2, b4) = pair_spec(a1, b3);
                assert(head + last =~= empty.push(a1).push(b2).push(c0).push(d) + empty);
                sort_pair_in_bag(empty.push(a1).push(b2), c0, d, empty);
                assert(empty.push(a1).push(b2).push(c1).push(d0) + empty =~= empty.push(a1).push(
                    b2,
                ).push(c1) + empty.push(d0));
                sort_pair_in_bag(empty.push(a1), b2, c1, empty.push(d0));
                assert(empty.push(a1).push(b3).push(c2) + empty.push(d0) =~= empty.push(a1).push(b3)
                    + empty.push(c2).push(d0));
                sort_pair_in_bag(empty, a1, b3, empty.push(c2).push(d0));
                assert(canonical_legs(legs) =~= empty.push(a2).push(b4) + empty.push(c2).push(d0));
            }
        }
    }
}

proof fn canonical_order(legs: Seq<OrderLeg>)
    requires
        1 <= legs.len() <= 4,
    ensures
        sorted_legs(canonical_legs(legs)),
        canonical_legs(legs).len() == legs.len(),
        canonical_legs(legs).to_multiset() == legs.to_multiset(),
{
    canonical_sorted(legs);
    canonical_bag(legs);
}

proof fn classification_shape(legs: Seq<OrderLeg>)
    requires
        1 <= legs.len() <= 4,
    ensures
        shape_of(legs, strategy_spec(legs)),
{
    canonical_order(legs);
    let ordered = canonical_legs(legs);
    let n = ordered.len() as int;
    shape_matches_spec(
        n,
        ordered[0],
        ordered[if n < 2 {
            0
        } else {
            1
        }],
        ordered[if n < 3 {
            n - 1
        } else {
            2
        }],
        ordered[n - 1],
    );
    assert(sorted_shape(ordered, strategy_spec(legs)));
}

pub open spec fn distinct_contracts(legs: Seq<OrderLeg>, n: int) -> bool {
    forall|i: int, j: int| 0 <= i < j < n ==> !#[trigger] symbol_eq(legs[i].symbol, legs[j].symbol)
}

proof fn symbol_keys_agree(a: OrderLeg, b: OrderLeg)
    requires
        before(a, b),
        before(b, a),
        same_root_spec(a.symbol.root, b.symbol.root),
    ensures
        symbol_eq(a.symbol, b.symbol),
{
    let x = a.symbol.date;
    let y = b.symbol.date;
    assert(date_code(x) == date_code(y));
    assert(x.year == y.year);
    assert(x.month == y.month);
    assert(x.day == y.day);
}

spec fn uniform_root(legs: Seq<OrderLeg>, root: [u8; 6]) -> bool {
    forall|i: int| 0 <= i < legs.len() ==> same_root_spec(#[trigger] legs[i].symbol.root, root)
}

proof fn bag_preserves_root(x: Seq<OrderLeg>, y: Seq<OrderLeg>, root: [u8; 6])
    requires
        x.to_multiset() == y.to_multiset(),
        uniform_root(x, root),
    ensures
        uniform_root(y, root),
{
    use vstd::seq_lib::to_multiset_contains;
    assert forall|i: int| 0 <= i < y.len() implies same_root_spec(
        #[trigger] y[i].symbol.root,
        root,
    ) by {
        let leg = y[i];
        assert(y.contains(leg));
        to_multiset_contains(y, leg);
        to_multiset_contains(x, leg);
        let j = choose|j: int| 0 <= j < x.len() && #[trigger] x[j] == leg;
        assert(same_root_spec(x[j].symbol.root, root));
    }
}

spec fn unique_order_keys(legs: Seq<OrderLeg>) -> bool {
    forall|i: int, j: int|
        0 <= i < legs.len() && 0 <= j < legs.len() && #[trigger] before(legs[i], legs[j]) && before(
            legs[j],
            legs[i],
        ) ==> legs[i] == legs[j]
}

proof fn unique_keys(origin: Seq<OrderLeg>, ordered: Seq<OrderLeg>)
    requires
        distinct_contracts(origin, origin.len() as int),
        ordered.len() > 0,
        origin.to_multiset() == ordered.to_multiset(),
        uniform_root(ordered, ordered[0].symbol.root),
    ensures
        unique_order_keys(ordered),
{
    use vstd::seq_lib::to_multiset_contains;
    assert forall|i: int, j: int|
        0 <= i < ordered.len() && 0 <= j < ordered.len() && #[trigger] before(
            ordered[i],
            ordered[j],
        ) && before(ordered[j], ordered[i]) implies ordered[i] == ordered[j] by {
        let a = ordered[i];
        let b = ordered[j];
        assert(ordered.contains(a) && ordered.contains(b));
        to_multiset_contains(ordered, a);
        to_multiset_contains(ordered, b);
        to_multiset_contains(origin, a);
        to_multiset_contains(origin, b);
        let k = choose|k: int| 0 <= k < origin.len() && #[trigger] origin[k] == a;
        let l = choose|l: int| 0 <= l < origin.len() && #[trigger] origin[l] == b;
        assert(same_root_spec(a.symbol.root, b.symbol.root));
        symbol_keys_agree(a, b);
        if k < l {
            assert(!symbol_eq(origin[k].symbol, origin[l].symbol));
        } else if l < k {
            assert(!symbol_eq(origin[l].symbol, origin[k].symbol));
            assert(symbol_eq(b.symbol, a.symbol));
        }
        assert(k == l);
    }
}

proof fn unique_sorted_bag(x: Seq<OrderLeg>, y: Seq<OrderLeg>)
    requires
        sorted_legs(x),
        sorted_legs(y),
        unique_order_keys(x),
        x.to_multiset() == y.to_multiset(),
    ensures
        x =~= y,
    decreases x.len(),
{
    use vstd::seq_lib::{to_multiset_contains, to_multiset_len, to_multiset_remove};
    to_multiset_len(x);
    to_multiset_len(y);
    if x.len() != 0 {
        assert(x.contains(x[0]) && y.contains(y[0]));
        to_multiset_contains(x, x[0]);
        to_multiset_contains(x, y[0]);
        to_multiset_contains(y, x[0]);
        to_multiset_contains(y, y[0]);
        let i = choose|i: int| 0 <= i < x.len() && #[trigger] x[i] == y[0];
        let j = choose|j: int| 0 <= j < y.len() && #[trigger] y[j] == x[0];
        assert(before(x[0], x[i]) && before(y[0], y[j]));
        assert(x[0] == y[0]);
        let a = x.drop_first();
        let b = y.drop_first();
        assert(a =~= x.remove(0) && b =~= y.remove(0));
        to_multiset_remove(x, 0);
        to_multiset_remove(y, 0);
        assert forall|i: int, j: int| 0 <= i <= j < a.len() implies #[trigger] before(
            a[i],
            a[j],
        ) by {
            assert(a[i] == x[i + 1] && a[j] == x[j + 1]);
        }
        assert forall|i: int, j: int| 0 <= i <= j < b.len() implies #[trigger] before(
            b[i],
            b[j],
        ) by {
            assert(b[i] == y[i + 1] && b[j] == y[j + 1]);
        }
        assert forall|i: int, j: int|
            0 <= i < a.len() && 0 <= j < a.len() && #[trigger] before(a[i], a[j]) && before(
                a[j],
                a[i],
            ) implies a[i] == a[j] by {
            assert(a[i] == x[i + 1] && a[j] == x[j + 1]);
        }
        unique_sorted_bag(a, b);
        assert forall|j: int| 0 <= j < x.len() implies x[j] == y[j] by {
            if j > 0 {
                assert(x[j] == a[j - 1] && y[j] == b[j - 1]);
            }
        }
        assert(x =~= y);
    }
}

proof fn mixed_root_is_custom(legs: Seq<OrderLeg>)
    requires
        1 <= legs.len() <= 4,
        !uniform_root(legs, legs[0].symbol.root),
    ensures
        sorted_shape(legs, Strategy::Custom),
{
    let n = legs.len() as int;
    let i = choose|i: int|
        0 <= i < n && !same_root_spec(#[trigger] legs[i].symbol.root, legs[0].symbol.root);
    assert(i != 0);
    let b = legs[if n < 2 {
        0
    } else {
        1
    }];
    let c = legs[if n < 3 {
        n - 1
    } else {
        2
    }];
    assert(shape_spec(n, legs[0], b, c, legs[n - 1]) == Strategy::Custom);
    shape_matches_spec(n, legs[0], b, c, legs[n - 1]);
}

/// Permuting execution legs leaves classification unchanged for tickets with
/// distinct contracts. The execution legs themselves retain their input order.
pub proof fn classification_is_order_independent(x: Seq<OrderLeg>, y: Seq<OrderLeg>)
    requires
        1 <= x.len() <= 4,
        x.len() == y.len(),
        distinct_contracts(x, x.len() as int),
        x.to_multiset() == y.to_multiset(),
    ensures
        strategy_spec(x) == strategy_spec(y),
{
    canonical_order(x);
    canonical_order(y);
    let a = canonical_legs(x);
    let b = canonical_legs(y);
    if uniform_root(a, a[0].symbol.root) {
        unique_keys(x, a);
        unique_sorted_bag(a, b);
    } else {
        if uniform_root(b, b[0].symbol.root) {
            bag_preserves_root(b, a, b[0].symbol.root);
            assert forall|i: int| 0 <= i < a.len() implies same_root_spec(
                #[trigger] a[i].symbol.root,
                a[0].symbol.root,
            ) by {};
            assert(false);
        }
        mixed_root_is_custom(a);
        mixed_root_is_custom(b);
        let n = a.len() as int;
        if strategy_spec(x) != Strategy::Custom {
            candidate_is_shape(
                strategy_spec(x),
                n,
                a[0],
                a[if n < 2 {
                    0
                } else {
                    1
                }],
                a[if n < 3 {
                    n - 1
                } else {
                    2
                }],
                a[n - 1],
            );
            assert(false);
        }
        if strategy_spec(y) != Strategy::Custom {
            candidate_is_shape(
                strategy_spec(y),
                n,
                b[0],
                b[if n < 2 {
                    0
                } else {
                    1
                }],
                b[if n < 3 {
                    n - 1
                } else {
                    2
                }],
                b[n - 1],
            );
            assert(false);
        }
    }
}

#[verifier::rlimit(15)]
fn classify(legs: &[OrderLeg]) -> (r: Strategy)
    requires
        1 <= legs.len() <= 4,
    ensures
        r == strategy_spec(legs@),
{
    reveal(canonical_legs);
    let count = legs.len();
    let a = legs[0];
    if count == 1 {
        assert(canonical_legs(legs@) =~= legs@);
        return Strategy::Single;
    }
    let (a, b) = sort_pair(a, legs[1]);
    if count == 2 {
        assert(canonical_legs(legs@) =~= Seq::empty().push(a).push(b));
        return shape(count, a, b, b, b);
    }
    let (b, c) = sort_pair(b, legs[2]);
    let (a, b) = sort_pair(a, b);
    if count == 3 {
        assert(canonical_legs(legs@) =~= Seq::empty().push(a).push(b).push(c));
        return shape(count, a, b, c, c);
    }
    let (c, d) = sort_pair(c, legs[3]);
    let (b, c) = sort_pair(b, c);
    let (a, b) = sort_pair(a, b);
    assert(canonical_legs(legs@) =~= Seq::empty().push(a).push(b).push(c).push(d));
    shape(count, a, b, c, d)
}

/// Expand a per-package leg quantity into contracts.
pub fn order_quantity(per_package: u32, packages: u32) -> (r: Option<u32>)
    ensures
        r == if (per_package as int) * packages <= u32::MAX {
            Some(((per_package as int) * packages) as u32)
        } else {
            None
        },
{
    per_package.checked_mul(packages)
}

/// Combine broker long and short contract counts.
pub fn net_position_quantity(long: u32, short: u32) -> (r: i64)
    ensures
        r == long as int - short as int,
{
    long as i64 - short as i64
}

pub open spec fn tick_spec(price: Price, tick: Price, round_up: bool) -> int {
    let rem = (price as int) % (tick as int);
    price as int - rem + if round_up && rem != 0 {
        tick as int
    } else {
        0int
    }
}

/// Floor or ceil a nonnegative price to a positive tick.
pub fn round_to_tick(price: Price, tick: Price, round_up: bool) -> (r: Result<Price, OrderError>)
    ensures
        r == if tick <= 0 {
            Err(OrderError::InvalidTick)
        } else if price < 0 {
            Err(OrderError::InvalidLimit)
        } else if tick_spec(price, tick, round_up) > i64::MAX {
            Err(OrderError::Overflow)
        } else {
            Ok(tick_spec(price, tick, round_up) as i64)
        },
        r.is_ok() ==> {
            let rounded = r.unwrap();
            &&& tick > 0
            &&& rounded as int % tick as int == 0
            &&& (round_up ==> rounded >= price)
            &&& (!round_up ==> rounded <= price)
        },
{
    if tick <= 0 {
        return Err(OrderError::InvalidTick);
    }
    if price < 0 {
        return Err(OrderError::InvalidLimit);
    }
    let rem = (price as u64) % (tick as u64);
    assert(rem == (price as int) % (tick as int));
    proof {
        vstd::arithmetic::div_mod::lemma_mod_bound(price as int, tick as int);
        if price < tick {
            vstd::arithmetic::div_mod::lemma_small_mod(price as nat, tick as nat);
        }
    }
    assert(0 <= rem <= price);
    let delta = if round_up && rem != 0 {
        tick as i128 - rem as i128
    } else {
        -(rem as i128)
    };
    let rounded = price as i128 + delta;
    assert(rounded == tick_spec(price, tick, round_up));
    proof {
        use vstd::arithmetic::div_mod::{lemma_fundamental_div_mod, lemma_mod_multiples_vanish};

        let p = price as int;
        let t = tick as int;
        lemma_fundamental_div_mod(p, t);
        let q = p / t;
        let ticks = if round_up && rem != 0 {
            assert(t * (q + 1) == t * q + t) by (nonlinear_arith);
            q + 1
        } else {
            q
        };
        assert(rounded == t * ticks);
        lemma_mod_multiples_vanish(ticks, 0, t);
    }
    if rounded > i64::MAX as i128 {
        Err(OrderError::Overflow)
    } else {
        Ok(rounded as i64)
    }
}

pub open spec fn permitted_effect(
    n: int,
    buys: bool,
    sells: bool,
    effect: PriceEffect,
    price: Price,
) -> bool {
    match effect {
        PriceEffect::Debit => buys && price > 0,
        PriceEffect::Credit => sells && price > 0,
        PriceEffect::Even => n > 1 && buys && sells && price == 0,
    }
}

pub open spec fn order_type_spec(n: int, effect: PriceEffect) -> OrderType {
    if n == 1 {
        OrderType::Limit
    } else {
        match effect {
            PriceEffect::Debit => OrderType::NetDebit,
            PriceEffect::Credit => OrderType::NetCredit,
            PriceEffect::Even => OrderType::NetZero,
        }
    }
}

pub open spec fn leg_error(legs: Seq<OrderLeg>, i: int) -> Option<OrderError>
    decreases i,
{
    if i <= 0 {
        None
    } else {
        let prior = leg_error(legs, i - 1);
        if prior.is_some() {
            prior
        } else if !valid_leg(legs[i - 1]) {
            Some(OrderError::InvalidLeg)
        } else if exists|j: int|
            0 <= j < i - 1 && symbol_eq(#[trigger] legs[j].symbol, legs[i - 1].symbol) {
            Some(OrderError::DuplicateLeg)
        } else {
            None
        }
    }
}

proof fn keep_leg_error(legs: Seq<OrderLeg>, i: int, n: int)
    requires
        0 <= i <= n,
        leg_error(legs, i).is_some(),
    ensures
        leg_error(legs, n) == leg_error(legs, i),
    decreases n - i,
{
    if n > i {
        keep_leg_error(legs, i, n - 1);
    }
}

proof fn checked_legs_distinct(legs: Seq<OrderLeg>, n: int)
    requires
        0 <= n <= legs.len(),
        leg_error(legs, n).is_none(),
    ensures
        distinct_contracts(legs, n),
    decreases n,
{
    if n > 0 {
        checked_legs_distinct(legs, n - 1);
        assert forall|i: int, j: int| 0 <= i < j < n implies !#[trigger] symbol_eq(
            legs[i].symbol,
            legs[j].symbol,
        ) by {};
    }
}

/// Round a net debit or buy down, and a net credit or sell up, so the limit
/// continues to protect the user's requested maximum debit or minimum credit.
pub fn normalize_order(legs: &[OrderLeg], effect: PriceEffect, price: Price, tick: Price) -> (r:
    Result<NormalizedOrder, OrderError>)
    ensures
        !(1 <= legs.len() <= 4) ==> r == Err(OrderError::LegCount),
        1 <= legs.len() <= 4 && leg_error(legs@, legs.len() as int).is_some() ==> r == Err(
            leg_error(legs@, legs.len() as int).unwrap(),
        ),
        1 <= legs.len() <= 4 && leg_error(legs@, legs.len() as int).is_none() ==> {
            let buys = exists|j: int|
                0 <= j < legs.len() && buy_spec(#[trigger] legs@[j].instruction);
            let sells = exists|j: int|
                0 <= j < legs.len() && !buy_spec(#[trigger] legs@[j].instruction);
            let limit = tick_spec(price, tick, effect == PriceEffect::Credit);
            if !permitted_effect(legs.len() as int, buys, sells, effect, price) {
                r == Err(OrderError::InvalidLimit)
            } else if tick <= 0 {
                r == Err(OrderError::InvalidTick)
            } else if limit > i64::MAX {
                r == Err(OrderError::Overflow)
            } else if effect != PriceEffect::Even && limit == 0 {
                r == Err(OrderError::InvalidLimit)
            } else {
                r.is_ok()
            }
        },
        r.is_ok() ==> {
            let order = r.unwrap();
            distinct_contracts(legs@, legs.len() as int) && order.units == units_spec(legs@)
                && greatest_units(legs@, order.units as int) && order.limit == tick_spec(
                price,
                tick,
                effect == PriceEffect::Credit,
            ) && order.order_type == order_type_spec(legs.len() as int, effect) && order.strategy
                == strategy_spec(legs@) && shape_of(legs@, order.strategy) && order.unit_legs@.len()
                == legs.len() && (forall|j: int|
                0 <= j < legs.len() ==> {
                    let leg = #[trigger] order.unit_legs@[j];
                    leg.symbol == legs@[j].symbol && leg.instruction == legs@[j].instruction
                        && leg.quantity == legs@[j].quantity / order.units && (order.units as int)
                        * leg.quantity == legs@[j].quantity
                })
        },
        r.is_ok() ==> {
            let limit = r.unwrap().limit;
            &&& tick > 0
            &&& limit as int % tick as int == 0
            &&& (effect == PriceEffect::Debit ==> limit <= price)
            &&& (effect == PriceEffect::Credit ==> limit >= price)
        },
{
    let n = legs.len();
    if n == 0 || n > 4 {
        return Err(OrderError::LegCount);
    }
    let mut units = 0;
    let mut buys = false;
    let mut sells = false;
    let mut i = 0;
    while i < n
        invariant
            i <= n == legs.len() <= 4,
            n > 0,
            leg_error(legs@, i as int).is_none(),
            units == units_spec(legs@.take(i as int)),
            i > 0 ==> units > 0,
            buys == (exists|j: int| 0 <= j < i && buy_spec(#[trigger] legs@[j].instruction)),
            sells == (exists|j: int| 0 <= j < i && !buy_spec(#[trigger] legs@[j].instruction)),
        decreases n - i,
    {
        let leg = legs[i];
        if !check_leg(leg) {
            assert(leg_error(legs@, i as int + 1) == Some(OrderError::InvalidLeg));
            proof {
                keep_leg_error(legs@, i as int + 1, n as int);
            }
            return Err(OrderError::InvalidLeg);
        }
        let mut j = 0;
        while j < i
            invariant
                j <= i < n == legs.len() <= 4,
                leg == legs@[i as int],
                valid_leg(leg),
                leg_error(legs@, i as int).is_none(),
                forall|k: int| 0 <= k < j ==> !symbol_eq(#[trigger] legs@[k].symbol, leg.symbol),
            decreases i - j,
        {
            if same_symbol(legs[j].symbol, leg.symbol) {
                assert(exists|k: int|
                    0 <= k < i && symbol_eq(#[trigger] legs@[k].symbol, legs@[i as int].symbol));
                assert(leg_error(legs@, i as int + 1) == Some(OrderError::DuplicateLeg));
                proof {
                    keep_leg_error(legs@, i as int + 1, n as int);
                }
                return Err(OrderError::DuplicateLeg);
            }
            j += 1;
        }
        assert(leg_error(legs@, i as int + 1).is_none());
        assert(legs@.take(i as int + 1).drop_last() =~= legs@.take(i as int));
        units = gcd(units, leg.quantity);
        if is_buy(leg.instruction) {
            buys = true;
        } else {
            sells = true;
        }
        i += 1;
    }
    assert(legs@.take(n as int) =~= legs@);
    proof {
        units_are_greatest(legs@, units as int);
        classification_shape(legs@);
        checked_legs_distinct(legs@, n as int);
    }
    let (allowed, order_type) = match effect {
        PriceEffect::Debit => (buys && price > 0, OrderType::NetDebit),
        PriceEffect::Credit => (sells && price > 0, OrderType::NetCredit),
        PriceEffect::Even => (n > 1 && buys && sells && price == 0, OrderType::NetZero),
    };
    if !allowed {
        return Err(OrderError::InvalidLimit);
    }
    let limit = round_to_tick(price, tick, effect == PriceEffect::Credit)?;
    assert(effect == PriceEffect::Debit ==> limit <= price);
    assert(effect == PriceEffect::Credit ==> limit >= price);
    if effect != PriceEffect::Even && limit == 0 {
        return Err(OrderError::InvalidLimit);
    }
    let mut unit_legs = Vec::new();
    let mut j = 0;
    while j < n
        invariant
            j <= n == legs.len(),
            units > 0,
            common_divisor(legs@, units as int),
            shape_of(legs@, strategy_spec(legs@)),
            distinct_contracts(legs@, legs.len() as int),
            unit_legs@.len() == j,
            forall|k: int|
                0 <= k < j ==> {
                    let leg: OrderLeg = #[trigger] unit_legs@[k];
                    leg.symbol == legs@[k].symbol && leg.instruction == legs@[k].instruction
                        && leg.quantity == legs@[k].quantity / units && (units as int)
                        * leg.quantity == legs@[k].quantity
                },
        decreases n - j,
    {
        let leg = legs[j];
        let quantity = leg.quantity / units;
        proof {
            assert(divides(units as int, legs@[j as int].quantity as int));
            vstd::arithmetic::div_mod::lemma_fundamental_div_mod(leg.quantity as int, units as int);
        }
        unit_legs.push(OrderLeg { quantity, ..leg });
        j += 1;
    }
    Ok(
        NormalizedOrder {
            strategy: classify(legs),
            units,
            unit_legs,
            order_type: if n == 1 {
                OrderType::Limit
            } else {
                order_type
            },
            limit,
        },
    )
}

} // verus!
