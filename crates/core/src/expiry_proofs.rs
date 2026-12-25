use super::*;

verus! {

pub open spec fn intrinsic_real(spot: real, strike: Price, right: Right) -> real {
    let signed = if right == Right::Call {
        spot - strike as real
    } else {
        strike as real - spot
    };
    if signed > 0.0real {
        signed
    } else {
        0.0real
    }
}

/// Mathematical expiry P/L, independent of machine overflow and valid at
/// every real spot. The prefix index counts the option legs included.
pub open spec fn expiry_pnl(legs: Seq<PayoffLeg>, terms: PayoffTerms, spot: real, n: int) -> real
    decreases n,
{
    if n <= 0 {
        terms.stock_shares as real * spot - terms.entry_debit as real - terms.fees as real
    } else {
        let leg = legs[n - 1];
        expiry_pnl(legs, terms, spot, n - 1) + weight(leg) as real * intrinsic_real(
            spot,
            leg.strike,
            leg.right,
        )
    }
}

pub proof fn expiry_node_value(legs: Seq<PayoffLeg>, terms: PayoffTerms, spot: Price, n: int)
    requires
        0 <= n <= legs.len(),
    ensures
        accumulation(legs, terms, spot, Values::Intrinsic, n).is_ok() ==> expiry_pnl(
            legs,
            terms,
            spot as real,
            n,
        ) == accumulation(legs, terms, spot, Values::Intrinsic, n).unwrap() as real,
    decreases n,
{
    reveal(accumulation);
    if n == 0 {
        let shares = terms.stock_shares as int;
        let x = spot as int;
        assert((shares * x) as real == shares as real * x as real) by (nonlinear_arith);
    } else if accumulation(legs, terms, spot, Values::Intrinsic, n).is_ok() {
        assert(accumulation(legs, terms, spot, Values::Intrinsic, n) == advance(
            accumulation(legs, terms, spot, Values::Intrinsic, n - 1),
            legs[n - 1],
            legs[0].settlement_at,
            Values::Intrinsic,
            n - 1,
            spot,
        ));
        assert(accumulation(legs, terms, spot, Values::Intrinsic, n - 1).is_ok());
        expiry_node_value(legs, terms, spot, n - 1);
        let leg = legs[n - 1];
        assert(intrinsic_real(spot as real, leg.strike, leg.right) == intrinsic_spec(
            spot,
            leg.strike,
            leg.right,
        ) as real);
        let w = weight(leg);
        let x = intrinsic_spec(spot, leg.strike, leg.right);
        assert((w * x) as real == w as real * x as real) by (nonlinear_arith);
    }
}

spec fn leg_slope(leg: PayoffLeg, left: Price) -> int {
    if leg.right == Right::Call && leg.strike <= left {
        weight(leg)
    } else if leg.right == Right::Put && left < leg.strike {
        -weight(leg)
    } else {
        0
    }
}

spec fn expiry_slope(legs: Seq<PayoffLeg>, stock: i64, left: Price, n: int) -> int
    decreases n,
{
    if n <= 0 {
        stock as int
    } else {
        expiry_slope(legs, stock, left, n - 1) + leg_slope(legs[n - 1], left)
    }
}

proof fn expiry_affine(legs: Seq<PayoffLeg>, terms: PayoffTerms, left: Price, spot: real, n: int)
    requires
        0 <= n <= legs.len(),
        left as real <= spot,
        forall|j: int|
            0 <= j < n ==> #[trigger] legs[j].strike <= left || spot <= legs[j].strike as real,
    ensures
        expiry_pnl(legs, terms, spot, n) == expiry_pnl(legs, terms, left as real, n) + expiry_slope(
            legs,
            terms.stock_shares,
            left,
            n,
        ) as real * (spot - left as real),
    decreases n,
{
    if n <= 0 {
        assert(terms.stock_shares as real * spot - terms.entry_debit as real - terms.fees as real
            == terms.stock_shares as real * left as real - terms.entry_debit as real
            - terms.fees as real + terms.stock_shares as real * (spot - left as real))
            by (nonlinear_arith);
    } else {
        expiry_affine(legs, terms, left, spot, n - 1);
        let leg = legs[n - 1];
        let w = weight(leg) as real;
        let a = intrinsic_real(left as real, leg.strike, leg.right);
        let b = intrinsic_real(spot, leg.strike, leg.right);
        let s = leg_slope(leg, left) as real;
        let k = leg.strike as real;
        let l = left as real;
        assert(leg.strike <= left || spot <= k);
        if leg.right == Right::Call && leg.strike <= left {
            assert(a == l - k && b == spot - k && s == w);
            assert(w * b == w * a + s * (spot - l)) by (nonlinear_arith)
                requires
                    a == l - k,
                    b == spot - k,
                    s == w,
            ;
        } else if leg.right == Right::Put && left < leg.strike {
            assert(a == k - l && b == k - spot && s == -w);
            assert(w * b == w * a + s * (spot - l)) by (nonlinear_arith)
                requires
                    a == k - l,
                    b == k - spot,
                    s == -w,
            ;
        } else {
            assert(a == 0.0real && b == 0.0real && s == 0.0real);
        }
        let prior = expiry_slope(legs, terms.stock_shares, left, n - 1) as real;
        assert((prior + s) * (spot - l) == prior * (spot - l) + s * (spot - l))
            by (nonlinear_arith);
    }
}

proof fn slope_on_tail(legs: Seq<PayoffLeg>, stock: i64, left: Price, n: int)
    requires
        0 <= n <= legs.len(),
        forall|j: int| 0 <= j < n ==> #[trigger] legs[j].strike <= left,
    ensures
        expiry_slope(legs, stock, left, n) == tail_sum(legs, n, stock),
    decreases n,
{
    if n > 0 {
        slope_on_tail(legs, stock, left, n - 1);
    }
}

pub proof fn node_order(nodes: Seq<CurvePoint>, i: int, j: int)
    requires
        sorted_curve(nodes),
        0 <= i <= j < nodes.len(),
    ensures
        i == j || nodes[i].spot < nodes[j].spot,
    decreases j - i,
{
    if i < j {
        node_order(nodes, i, j - 1);
    }
}

pub open spec fn interpolate(a: CurvePoint, b: CurvePoint, spot: real) -> real {
    let width = b.spot as real - a.spot as real;
    ((b.spot as real - spot) * a.pnl as real + (spot - a.spot as real) * b.pnl as real) / width
}

pub open spec fn expiry_linear(
    legs: Seq<PayoffLeg>,
    terms: PayoffTerms,
    nodes: Seq<CurvePoint>,
) -> bool {
    (forall|i: int, spot: real|
        0 <= i && i + 1 < nodes.len() && nodes[i].spot as real <= spot <= nodes[i + 1].spot as real
            ==> expiry_pnl(legs, terms, spot, legs.len() as int) == #[trigger] interpolate(
            nodes[i],
            nodes[i + 1],
            spot,
        )) && (forall|spot: real|
        nodes.last().spot as real <= spot ==> #[trigger] expiry_pnl(
            legs,
            terms,
            spot,
            legs.len() as int,
        ) == nodes.last().pnl as real + tail_sum(
            legs,
            legs.len() as int,
            terms.stock_shares,
        ) as real * (spot - nodes.last().spot as real))
}

proof fn affine_interpolation(x: real, y: real, v: real, w: real, slope: real, spot: real)
    requires
        y > x,
        w == v + slope * (y - x),
    ensures
        v + slope * (spot - x) == ((y - spot) * v + (spot - x) * w) / (y - x),
{
    assert((v + slope * (spot - x)) * (y - x) == (y - spot) * v + (spot - x) * w)
        by (nonlinear_arith)
        requires
            w == v + slope * (y - x),
    ;
    assert(v + slope * (spot - x) == ((y - spot) * v + (spot - x) * w) / (y - x))
        by (nonlinear_arith)
        requires
            y > x,
            (v + slope * (spot - x)) * (y - x) == (y - spot) * v + (spot - x) * w,
    ;
}

proof fn node_pnl(legs: Seq<PayoffLeg>, terms: PayoffTerms, nodes: Seq<CurvePoint>, i: int)
    requires
        0 <= i < nodes.len(),
        exact_nodes(legs, terms, nodes),
    ensures
        expiry_pnl(legs, terms, nodes[i].spot as real, legs.len() as int) == nodes[i].pnl as real,
{
    reveal(exact_nodes);
    let point = nodes[i];
    assert(payoff_spec(legs, terms, point.spot, Values::Intrinsic) == Ok(point.pnl));
    expiry_node_value(legs, terms, point.spot, legs.len() as int);
}

proof fn no_strike_inside(legs: Seq<PayoffLeg>, nodes: Seq<CurvePoint>, i: int, j: int)
    requires
        0 <= i && i + 1 < nodes.len(),
        0 <= j < legs.len(),
        sorted_curve(nodes),
        strike_nodes(legs, nodes, i64::MAX),
        legs[j].strike > 0,
    ensures
        legs[j].strike <= nodes[i].spot || nodes[i + 1].spot <= legs[j].strike,
{
    reveal(strike_nodes);
    let k = legs[j].strike;
    let index = choose|index: int| 0 < index < nodes.len() && #[trigger] nodes[index].spot == k;
    if index <= i {
        node_order(nodes, index, i);
    } else {
        node_order(nodes, i + 1, index);
    }
}

proof fn expiry_edge(
    legs: Seq<PayoffLeg>,
    terms: PayoffTerms,
    nodes: Seq<CurvePoint>,
    i: int,
    spot: real,
)
    requires
        0 <= i && i + 1 < nodes.len(),
        sorted_curve(nodes),
        nodes[i].spot as real <= spot <= nodes[i + 1].spot as real,
        strike_nodes(legs, nodes, i64::MAX),
        exact_nodes(legs, terms, nodes),
        forall|j: int| 0 <= j < legs.len() ==> leg_valid(#[trigger] legs[j]),
    ensures
        expiry_pnl(legs, terms, spot, legs.len() as int) == interpolate(
            nodes[i],
            nodes[i + 1],
            spot,
        ),
{
    let n = legs.len() as int;
    let a = nodes[i];
    let b = nodes[i + 1];
    assert forall|j: int| 0 <= j < n implies #[trigger] legs[j].strike <= a.spot || b.spot
        <= legs[j].strike by {
        no_strike_inside(legs, nodes, i, j);
    }
    expiry_affine(legs, terms, a.spot, spot, n);
    expiry_affine(legs, terms, a.spot, b.spot as real, n);
    node_pnl(legs, terms, nodes, i);
    node_pnl(legs, terms, nodes, i + 1);
    let x = a.spot as real;
    let y = b.spot as real;
    let v = a.pnl as real;
    let w = b.pnl as real;
    let slope = expiry_slope(legs, terms.stock_shares, a.spot, n) as real;
    affine_interpolation(x, y, v, w, slope, spot);
}

proof fn expiry_last(legs: Seq<PayoffLeg>, terms: PayoffTerms, nodes: Seq<CurvePoint>)
    requires
        nodes.len() > 0,
        sorted_curve(nodes),
        strike_nodes(legs, nodes, i64::MAX),
        exact_nodes(legs, terms, nodes),
        forall|j: int| 0 <= j < legs.len() ==> leg_valid(#[trigger] legs[j]),
    ensures
        forall|spot: real|
            nodes.last().spot as real <= spot ==> #[trigger] expiry_pnl(
                legs,
                terms,
                spot,
                legs.len() as int,
            ) == nodes.last().pnl as real + tail_sum(
                legs,
                legs.len() as int,
                terms.stock_shares,
            ) as real * (spot - nodes.last().spot as real),
{
    reveal(strike_nodes);
    let n = legs.len() as int;
    let last_index = nodes.len() as int - 1;
    let last = nodes[last_index];
    assert forall|j: int| 0 <= j < n implies #[trigger] legs[j].strike <= last.spot by {
        let k = legs[j].strike;
        let index = choose|index: int| 0 < index < nodes.len() && #[trigger] nodes[index].spot == k;
        node_order(nodes, index, last_index);
    }
    slope_on_tail(legs, terms.stock_shares, last.spot, n);
    node_pnl(legs, terms, nodes, last_index);
    assert forall|spot: real| last.spot as real <= spot implies #[trigger] expiry_pnl(
        legs,
        terms,
        spot,
        n,
    ) == last.pnl as real + tail_sum(legs, n, terms.stock_shares) as real * (spot
        - last.spot as real) by {
        expiry_affine(legs, terms, last.spot, spot, n);
    }
}

pub proof fn prove_expiry_linear(legs: Seq<PayoffLeg>, terms: PayoffTerms, nodes: Seq<CurvePoint>)
    requires
        nodes.len() > 0,
        sorted_curve(nodes),
        strike_nodes(legs, nodes, i64::MAX),
        exact_nodes(legs, terms, nodes),
        forall|j: int| 0 <= j < legs.len() ==> leg_valid(#[trigger] legs[j]),
    ensures
        expiry_linear(legs, terms, nodes),
{
    assert forall|i: int, spot: real|
        0 <= i && i + 1 < nodes.len() && nodes[i].spot as real <= spot <= nodes[i
            + 1].spot as real implies expiry_pnl(legs, terms, spot, legs.len() as int)
        == #[trigger] interpolate(nodes[i], nodes[i + 1], spot) by {
        expiry_edge(legs, terms, nodes, i, spot);
    }
    expiry_last(legs, terms, nodes);
}

} // verus!
