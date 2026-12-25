use super::*;

verus! {

pub open spec fn spot_real(point: RationalSpot) -> real {
    point.numerator as real / point.denominator as real
}

proof fn at_coordinate(spot: Price)
    ensures
        spot_real(coordinate(spot)) == spot as real,
{
    let x = spot as real;
    assert(x / 1.0real == x) by (nonlinear_arith);
}

pub open spec fn contains_zero(span: ZeroSpan, spot: real) -> bool {
    spot_real(span.low) <= spot && match span.high {
        Some(high) => spot <= spot_real(high),
        None => true,
    }
}

pub open spec fn contains_profit(band: ProfitBand, spot: real) -> bool {
    (spot_real(band.low) < spot || band.includes_low && spot_real(band.low) == spot)
        && match band.high {
        Some(high) => spot < spot_real(high) || band.includes_high && spot == spot_real(high),
        None => true,
    }
}

pub open spec fn any_zero(spans: Seq<ZeroSpan>, spot: real) -> bool {
    exists|i: int| 0 <= i < spans.len() && contains_zero(#[trigger] spans[i], spot)
}

pub open spec fn any_profit(bands: Seq<ProfitBand>, spot: real) -> bool {
    exists|i: int| 0 <= i < bands.len() && contains_profit(#[trigger] bands[i], spot)
}

pub open spec fn zone_zero(zone: Segment, spot: real) -> bool {
    match zone.zero {
        Some(span) => contains_zero(span, spot),
        None => false,
    }
}

pub open spec fn zone_profit(zone: Segment, spot: real) -> bool {
    match zone.profit {
        Some(band) => contains_profit(band, spot),
        None => false,
    }
}

pub open spec fn on_edge(a: CurvePoint, b: CurvePoint, spot: real) -> bool {
    a.spot as real <= spot <= b.spot as real
}

pub open spec fn on_ray(last: CurvePoint, tail: TailSlope, spot: real) -> bool {
    match tail {
        TailSlope::Known { .. } => last.spot as real <= spot,
        TailSlope::Indeterminate => last.spot as real == spot,
    }
}

pub open spec fn ray_value(last: CurvePoint, tail: TailSlope, spot: real) -> real {
    match tail {
        TailSlope::Known { numerator, denominator } => last.pnl as real + (spot - last.spot as real)
            * numerator as real / denominator as real,
        TailSlope::Indeterminate => last.pnl as real,
    }
}

proof fn sign_relative_to_root(value: real, x: real, root: real, slope: real)
    requires
        value == slope * (x - root),
        slope != 0.0real,
    ensures
        value == 0.0real <==> x == root,
        value > 0.0real <==> if slope > 0.0real {
            x > root
        } else {
            x < root
        },
{
    assert(value == 0.0real <==> x == root) by (nonlinear_arith)
        requires
            value == slope * (x - root),
            slope != 0.0real,
    ;
    assert(value > 0.0real <==> if slope > 0.0real {
        x > root
    } else {
        x < root
    }) by (nonlinear_arith)
        requires
            value == slope * (x - root),
            slope != 0.0real,
    ;
}

proof fn cast_product(a: int, b: int)
    ensures
        (a * b) as real == a as real * b as real,
{
    assert((a * b) as real == a as real * b as real) by (nonlinear_arith);
}

proof fn factor_line(l: real, r: real, x: real, y: real, spot: real, root: real)
    requires
        root * (y - x) == l * y - r * x,
    ensures
        (r - spot) * x + (spot - l) * y == (y - x) * (spot - root),
{
    assert((r - spot) * x + (spot - l) * y == (y - x) * spot + r * x - l * y) by (nonlinear_arith);
    assert((y - x) * (spot - root) == (y - x) * spot - root * (y - x)) by (nonlinear_arith);
}

proof fn crossing_coordinate(a: CurvePoint, b: CurvePoint)
    requires
        0 <= a.spot < b.spot,
        a.pnl != 0,
        b.pnl != 0,
    ensures
        spot_real(crossing(a, b)) == (a.spot as real * abs_cash(b.pnl) as real + b.spot as real
            * abs_cash(a.pnl) as real) / (abs_cash(a.pnl) as real + abs_cash(b.pnl) as real),
{
    let l = a.spot as int;
    let r = b.spot as int;
    let p = abs_cash(a.pnl);
    let q = abs_cash(b.pnl);
    assert(0 <= l * q <= i64::MAX as int * (-(i64::MIN as int))) by (nonlinear_arith)
        requires
            0 <= l <= i64::MAX,
            0 <= q <= -(i64::MIN as int),
    ;
    assert(0 <= r * p <= i64::MAX as int * (-(i64::MIN as int))) by (nonlinear_arith)
        requires
            0 <= r <= i64::MAX,
            0 <= p <= -(i64::MIN as int),
    ;
    assert(crossing(a, b).numerator as int == l * q + r * p);
    assert(crossing(a, b).denominator as int == p + q);
    cast_product(l, q);
    cast_product(r, p);
}

proof fn tail_coordinate(last: CurvePoint, num: i64, den: u32)
    requires
        last.spot >= 0,
    ensures
        spot_real(tail_crossing(last, num, den)) == (last.spot as real * abs_cash(num) as real
            + den as real * abs_cash(last.pnl) as real) / abs_cash(num) as real,
{
    let l = last.spot as int;
    let s = abs_cash(num);
    let d = den as int;
    let p = abs_cash(last.pnl);
    assert(0 <= l * s <= i64::MAX as int * (-(i64::MIN as int))) by (nonlinear_arith)
        requires
            0 <= l <= i64::MAX,
            0 <= s <= -(i64::MIN as int),
    ;
    assert(0 <= d * p <= u32::MAX as int * (-(i64::MIN as int))) by (nonlinear_arith)
        requires
            0 <= d <= u32::MAX,
            0 <= p <= -(i64::MIN as int),
    ;
    assert(tail_crossing(last, num, den).numerator as int == l * s + d * p);
    assert(tail_crossing(last, num, den).denominator as int == s);
    cast_product(l, s);
    cast_product(d, p);
}

proof fn edge_signs(a: CurvePoint, b: CurvePoint, spot: real)
    requires
        0 <= a.spot < b.spot,
    ensures
        zone_zero(segment_spec(a, b), spot) <==> on_edge(a, b, spot) && interpolate(a, b, spot)
            == 0.0real,
        zone_profit(segment_spec(a, b), spot) <==> on_edge(a, b, spot) && interpolate(a, b, spot)
            > 0.0real,
        segment_spec(a, b).zero.is_some() ==> zero_ordered(segment_spec(a, b).zero.unwrap()),
        segment_spec(a, b).profit.is_some() ==> band_ordered(segment_spec(a, b).profit.unwrap()),
{
    let l = a.spot as real;
    let r = b.spot as real;
    at_coordinate(a.spot);
    at_coordinate(b.spot);
    let x = a.pnl as real;
    let y = b.pnl as real;
    let scaled = (r - spot) * x + (spot - l) * y;
    let value = interpolate(a, b, spot);
    assert(value == 0.0real <==> scaled == 0.0real) by (nonlinear_arith)
        requires
            value == scaled / (r - l),
            l < r,
    ;
    assert(value > 0.0real <==> scaled > 0.0real) by (nonlinear_arith)
        requires
            value == scaled / (r - l),
            l < r,
    ;
    if x == 0.0real || y == 0.0real || x < 0.0real && y < 0.0real || x > 0.0real && y > 0.0real {
        if l <= spot <= r {
            assert(scaled == 0.0real <==> (spot == r || x == 0.0real) && (spot == l || y
                == 0.0real)) by (nonlinear_arith)
                requires
                    l <= spot <= r,
                    l < r,
                    scaled == (r - spot) * x + (spot - l) * y,
                    x >= 0.0real && y >= 0.0real || x <= 0.0real && y <= 0.0real,
            ;
            assert(scaled > 0.0real <==> x > 0.0real && spot < r || y > 0.0real && l < spot)
                by (nonlinear_arith)
                requires
                    l <= spot <= r,
                    l < r,
                    scaled == (r - spot) * x + (spot - l) * y,
                    x >= 0.0real && y >= 0.0real || x <= 0.0real && y <= 0.0real,
            ;
        }
    } else {
        let root = spot_real(crossing(a, b));
        let z = (y - x);
        let p = if x < 0.0real {
            -x
        } else {
            x
        };
        let q = if y < 0.0real {
            -y
        } else {
            y
        };
        crossing_coordinate(a, b);
        assert(root == (l * q + r * p) / (p + q));
        assert(l < root < r) by (nonlinear_arith)
            requires
                root == (l * q + r * p) / (p + q),
                p > 0.0real,
                q > 0.0real,
                l < r,
        ;
        assert(root * (p + q) == l * q + r * p) by (nonlinear_arith)
            requires
                root == (l * q + r * p) / (p + q),
                p + q > 0.0real,
        ;
        if x < 0.0real {
            assert(z == p + q && p == -x && q == y);
            assert(root * z == l * y - r * x) by (nonlinear_arith)
                requires
                    root * (p + q) == l * q + r * p,
                    z == p + q,
                    p == -x,
                    q == y,
            ;
        } else {
            assert(z == -(p + q) && p == x && q == -y);
            assert(root * z == l * y - r * x) by (nonlinear_arith)
                requires
                    root * (p + q) == l * q + r * p,
                    z == -(p + q),
                    p == x,
                    q == -y,
            ;
        }
        factor_line(l, r, x, y, spot, root);
        sign_relative_to_root(scaled, spot, root, z);
    }
}

proof fn tail_signs(last: CurvePoint, tail: TailSlope, spot: real)
    requires
        last.spot >= 0,
        tail_valid(tail),
    ensures
        zone_zero(ray_spec(last, tail), spot) <==> on_ray(last, tail, spot) && ray_value(
            last,
            tail,
            spot,
        ) == 0.0real,
        zone_profit(ray_spec(last, tail), spot) <==> on_ray(last, tail, spot) && ray_value(
            last,
            tail,
            spot,
        ) > 0.0real,
        ray_spec(last, tail).zero.is_some() ==> zero_ordered(ray_spec(last, tail).zero.unwrap()),
        ray_spec(last, tail).profit.is_some() ==> band_ordered(
            ray_spec(last, tail).profit.unwrap(),
        ),
{
    at_coordinate(last.spot);
    if let TailSlope::Known { numerator, denominator } = tail {
        let l = last.spot as real;
        let p = last.pnl as real;
        let n = numerator as real;
        let d = denominator as real;
        let scaled = p * d + (spot - l) * n;
        let value = ray_value(last, tail, spot);
        assert(value == scaled / d) by (nonlinear_arith)
            requires
                value == p + (spot - l) * n / d,
                scaled == p * d + (spot - l) * n,
                d > 0.0real,
        ;
        assert(value == 0.0real <==> scaled == 0.0real) by (nonlinear_arith)
            requires
                value == scaled / d,
                d > 0.0real,
        ;
        assert(value > 0.0real <==> scaled > 0.0real) by (nonlinear_arith)
            requires
                value == scaled / d,
                d > 0.0real,
        ;
        if p > 0.0real && n < 0.0real || p < 0.0real && n > 0.0real {
            let root = spot_real(tail_crossing(last, numerator, denominator));
            let s = if n < 0.0real {
                -n
            } else {
                n
            };
            let y = if p < 0.0real {
                -p
            } else {
                p
            };
            tail_coordinate(last, numerator, denominator);
            assert(root == (l * s + d * y) / s);
            assert(root > l) by (nonlinear_arith)
                requires
                    root == (l * s + d * y) / s,
                    s > 0.0real,
                    d > 0.0real,
                    y > 0.0real,
            ;
            assert(scaled == n * (spot - root)) by (nonlinear_arith)
                requires
                    scaled == p * d + (spot - l) * n,
                    root == (l * s + d * y) / s,
                    p > 0.0real && n < 0.0real && s == -n && y == p || p < 0.0real && n > 0.0real
                        && s == n && y == -p,
            ;
            sign_relative_to_root(scaled, spot, root, n);
        } else if l <= spot {
            assert(scaled == 0.0real <==> p == 0.0real && (n == 0.0real || spot == l))
                by (nonlinear_arith)
                requires
                    scaled == p * d + (spot - l) * n,
                    d > 0.0real,
                    l <= spot,
                    p >= 0.0real && n >= 0.0real || p <= 0.0real && n <= 0.0real,
            ;
            assert(scaled > 0.0real <==> p > 0.0real || n > 0.0real && l < spot)
                by (nonlinear_arith)
                requires
                    scaled == p * d + (spot - l) * n,
                    d > 0.0real,
                    l <= spot,
                    p >= 0.0real && n >= 0.0real || p <= 0.0real && n <= 0.0real,
            ;
        }
    }
}

spec fn zero_ordered(span: ZeroSpan) -> bool {
    match span.high {
        Some(high) => spot_real(span.low) <= spot_real(high),
        None => true,
    }
}

spec fn band_ordered(band: ProfitBand) -> bool {
    match band.high {
        Some(high) => spot_real(band.low) < spot_real(high) || spot_real(band.low) == spot_real(
            high,
        ) && band.includes_low && band.includes_high,
        None => true,
    }
}

proof fn zero_push(spans: Seq<ZeroSpan>, span: ZeroSpan, spot: real)
    ensures
        any_zero(spans.push(span), spot) <==> any_zero(spans, spot) || contains_zero(span, spot),
{
    let joined = spans.push(span);
    assert(joined[spans.len() as int] == span);
    if any_zero(joined, spot) {
        let i = choose|i: int| 0 <= i < joined.len() && contains_zero(#[trigger] joined[i], spot);
        if i < spans.len() {
            assert(joined[i] == spans[i]);
        }
    }
    if any_zero(spans, spot) {
        let i = choose|i: int| 0 <= i < spans.len() && contains_zero(#[trigger] spans[i], spot);
        assert(joined[i] == spans[i]);
    }
}

proof fn profit_push(bands: Seq<ProfitBand>, band: ProfitBand, spot: real)
    ensures
        any_profit(bands.push(band), spot) <==> any_profit(bands, spot) || contains_profit(
            band,
            spot,
        ),
{
    let joined = bands.push(band);
    assert(joined[bands.len() as int] == band);
    if any_profit(joined, spot) {
        let i = choose|i: int| 0 <= i < joined.len() && contains_profit(#[trigger] joined[i], spot);
        if i < bands.len() {
            assert(joined[i] == bands[i]);
        }
    }
    if any_profit(bands, spot) {
        let i = choose|i: int| 0 <= i < bands.len() && contains_profit(#[trigger] bands[i], spot);
        assert(joined[i] == bands[i]);
    }
}

proof fn zero_union(spans: Seq<ZeroSpan>, zone: Segment, spot: real)
    requires
        forall|i: int| 0 <= i < spans.len() ==> zero_ordered(#[trigger] spans[i]),
        zone.zero.is_some() ==> zero_ordered(zone.zero.unwrap()),
    ensures
        any_zero(add_zero(spans, zone.zero), spot) <==> any_zero(spans, spot) || zone_zero(
            zone,
            spot,
        ),
        forall|i: int|
            0 <= i < add_zero(spans, zone.zero).len() ==> zero_ordered(
                #[trigger] add_zero(spans, zone.zero)[i],
            ),
{
    if let Some(span) = zone.zero {
        if spans.len() > 0 && spans.last().high == Some(span.low) {
            let last = spans.last();
            let prior = spans.drop_last();
            let merged = ZeroSpan { low: last.low, high: span.high };
            assert(spans =~= prior.push(last));
            assert(zero_ordered(last));
            assert(zero_ordered(merged));
            assert(contains_zero(merged, spot) <==> contains_zero(last, spot) || contains_zero(
                span,
                spot,
            ));
            zero_push(prior, last, spot);
            zero_push(prior, merged, spot);
        } else {
            zero_push(spans, span, spot);
        }
    }
}

proof fn band_union(bands: Seq<ProfitBand>, zone: Segment, spot: real)
    requires
        forall|i: int| 0 <= i < bands.len() ==> band_ordered(#[trigger] bands[i]),
        zone.profit.is_some() ==> band_ordered(zone.profit.unwrap()),
    ensures
        any_profit(add_profit(bands, zone.profit), spot) <==> any_profit(bands, spot)
            || zone_profit(zone, spot),
        forall|i: int|
            0 <= i < add_profit(bands, zone.profit).len() ==> band_ordered(
                #[trigger] add_profit(bands, zone.profit)[i],
            ),
{
    if let Some(band) = zone.profit {
        if bands.len() > 0 && bands.last().high == Some(band.low) && (bands.last().includes_high
            || band.includes_low) {
            let last = bands.last();
            let prior = bands.drop_last();
            let merged = ProfitBand {
                low: last.low,
                high: band.high,
                includes_low: last.includes_low,
                includes_high: band.includes_high,
            };
            assert(bands =~= prior.push(last));
            assert(band_ordered(last));
            assert(band_ordered(merged));
            assert(contains_profit(merged, spot) <==> contains_profit(last, spot)
                || contains_profit(band, spot));
            profit_push(prior, last, spot);
            profit_push(prior, merged, spot);
        } else {
            profit_push(bands, band, spot);
        }
    }
}

pub open spec fn edge_covers(nodes: Seq<CurvePoint>, n: int, spot: real) -> bool {
    exists|i: int| 0 <= i && i + 1 < n && #[trigger] on_edge(nodes[i], nodes[i + 1], spot)
}

proof fn all_edges_cover(nodes: Seq<CurvePoint>, n: int, spot: real)
    requires
        0 < n <= nodes.len(),
        sorted_curve(nodes),
        nodes[0].spot as real <= spot < nodes[n - 1].spot as real,
    ensures
        edge_covers(nodes, n, spot),
    decreases n,
{
    let i = n - 2;
    assert(0 <= i && i + 1 < n);
    if nodes[i].spot as real <= spot {
        assert(on_edge(nodes[i], nodes[i + 1], spot));
        assert(exists|j: int|
            j == i && 0 <= j && j + 1 < n && #[trigger] on_edge(nodes[j], nodes[j + 1], spot));
    } else {
        all_edges_cover(nodes, n - 1, spot);
        let i = choose|i: int|
            0 <= i && i + 1 < n - 1 && #[trigger] on_edge(nodes[i], nodes[i + 1], spot);
        assert(on_edge(nodes[i], nodes[i + 1], spot));
    }
}

pub open spec fn curve_edge(nodes: Seq<CurvePoint>, spot: real) -> int {
    choose|i: int| 0 <= i && i + 1 < nodes.len() && #[trigger] on_edge(nodes[i], nodes[i + 1], spot)
}

pub open spec fn curve_value(nodes: Seq<CurvePoint>, tail: TailSlope, spot: real) -> real {
    if nodes.last().spot as real <= spot {
        ray_value(nodes.last(), tail, spot)
    } else {
        let i = curve_edge(nodes, spot);
        interpolate(nodes[i], nodes[i + 1], spot)
    }
}

proof fn at_edge_end(a: CurvePoint, b: CurvePoint)
    requires
        a.spot < b.spot,
    ensures
        interpolate(a, b, a.spot as real) == a.pnl as real,
        interpolate(a, b, b.spot as real) == b.pnl as real,
{
    let w = b.spot as real - a.spot as real;
    let x = a.pnl as real;
    let y = b.pnl as real;
    assert(w * x / w == x) by (nonlinear_arith)
        requires
            w > 0.0real,
    ;
    assert(w * y / w == y) by (nonlinear_arith)
        requires
            w > 0.0real,
    ;
    assert(0.0real * x == 0.0real && 0.0real * y == 0.0real) by (nonlinear_arith);
    assert(interpolate(a, b, a.spot as real) == w * x / w);
    assert(interpolate(a, b, b.spot as real) == w * y / w);
}

proof fn at_ray_start(last: CurvePoint, tail: TailSlope)
    requires
        tail_valid(tail),
    ensures
        ray_value(last, tail, last.spot as real) == last.pnl as real,
{
    if let TailSlope::Known { numerator, denominator } = tail {
        let n = numerator as real;
        let d = denominator as real;
        assert(0.0real * n / d == 0.0real) by (nonlinear_arith)
            requires
                d > 0.0real,
        ;
    }
}

proof fn edge_agrees(nodes: Seq<CurvePoint>, tail: TailSlope, i: int, spot: real)
    requires
        0 <= i && i + 1 < nodes.len(),
        sorted_curve(nodes),
        tail_valid(tail),
        on_edge(nodes[i], nodes[i + 1], spot),
    ensures
        curve_value(nodes, tail, spot) == interpolate(nodes[i], nodes[i + 1], spot),
{
    at_edge_end(nodes[i], nodes[i + 1]);
    let last = nodes.len() as int - 1;
    if spot >= nodes[last].spot as real {
        node_order(nodes, i + 1, last);
        assert(i + 1 == last);
        assert(spot == nodes[last].spot as real);
        at_ray_start(nodes[last], tail);
        assert(curve_value(nodes, tail, spot) == nodes[last].pnl as real);
    } else {
        assert(edge_covers(nodes, nodes.len() as int, spot));
        let j = curve_edge(nodes, spot);
        at_edge_end(nodes[j], nodes[j + 1]);
        if i < j {
            node_order(nodes, i + 1, j);
            assert(i + 1 == j && spot == nodes[j].spot as real);
        } else if j < i {
            node_order(nodes, j + 1, i);
            assert(j + 1 == i && spot == nodes[i].spot as real);
        }
    }
}

proof fn prefix_signs(nodes: Seq<CurvePoint>, tail: TailSlope, n: int, spot: real)
    requires
        1 <= n <= nodes.len(),
        sorted_curve(nodes),
        tail_valid(tail),
    ensures
        any_zero(prefix_zones(nodes, n).0, spot) <==> edge_covers(nodes, n, spot) && curve_value(
            nodes,
            tail,
            spot,
        ) == 0.0real,
        any_profit(prefix_zones(nodes, n).1, spot) <==> edge_covers(nodes, n, spot) && curve_value(
            nodes,
            tail,
            spot,
        ) > 0.0real,
        forall|i: int|
            0 <= i < prefix_zones(nodes, n).0.len() ==> zero_ordered(
                #[trigger] prefix_zones(nodes, n).0[i],
            ),
        forall|i: int|
            0 <= i < prefix_zones(nodes, n).1.len() ==> band_ordered(
                #[trigger] prefix_zones(nodes, n).1[i],
            ),
    decreases n,
{
    reveal(prefix_zones);
    if n > 1 {
        prefix_signs(nodes, tail, n - 1, spot);
        let i = n - 2;
        let a = nodes[i];
        let b = nodes[i + 1];
        edge_signs(a, b, spot);
        if on_edge(a, b, spot) {
            edge_agrees(nodes, tail, i, spot);
        }
        let edge = segment_spec(a, b);
        zero_union(prefix_zones(nodes, n - 1).0, edge, spot);
        band_union(prefix_zones(nodes, n - 1).1, edge, spot);
        if edge_covers(nodes, n, spot) {
            let j = choose|j: int|
                0 <= j && j + 1 < n && #[trigger] on_edge(nodes[j], nodes[j + 1], spot);
            assert(j == i || edge_covers(nodes, n - 1, spot));
        }
        if edge_covers(nodes, n - 1, spot) {
            let j = choose|j: int|
                0 <= j && j + 1 < n - 1 && #[trigger] on_edge(nodes[j], nodes[j + 1], spot);
            assert(on_edge(nodes[j], nodes[j + 1], spot));
            assert(edge_covers(nodes, n, spot));
        }
    }
}

pub open spec fn curve_domain(nodes: Seq<CurvePoint>, tail: TailSlope, spot: real) -> bool {
    nodes[0].spot as real <= spot && (tail is Known || spot <= nodes.last().spot as real)
}

proof fn curve_signs_at(nodes: Seq<CurvePoint>, tail: TailSlope, spot: real)
    requires
        nodes.len() > 0,
        sorted_curve(nodes),
        tail_valid(tail),
    ensures
        any_zero(
            add_zero(prefix_zones(nodes, nodes.len() as int).0, ray_spec(nodes.last(), tail).zero),
            spot,
        ) <==> curve_domain(nodes, tail, spot) && curve_value(nodes, tail, spot) == 0.0real,
        any_profit(
            add_profit(
                prefix_zones(nodes, nodes.len() as int).1,
                ray_spec(nodes.last(), tail).profit,
            ),
            spot,
        ) <==> curve_domain(nodes, tail, spot) && curve_value(nodes, tail, spot) > 0.0real,
{
    let n = nodes.len() as int;
    let last = nodes[n - 1];
    prefix_signs(nodes, tail, n, spot);
    tail_signs(last, tail, spot);
    zero_union(prefix_zones(nodes, n).0, ray_spec(last, tail), spot);
    band_union(prefix_zones(nodes, n).1, ray_spec(last, tail), spot);
    if curve_domain(nodes, tail, spot) && spot < last.spot as real {
        all_edges_cover(nodes, n, spot);
    }
    if edge_covers(nodes, n, spot) {
        let i = choose|i: int|
            0 <= i && i + 1 < n && #[trigger] on_edge(nodes[i], nodes[i + 1], spot);
        node_order(nodes, 0, i);
        node_order(nodes, i + 1, n - 1);
    }
    if on_ray(last, tail, spot) {
        node_order(nodes, 0, n - 1);
    }
}

pub open spec fn geometry_signs(nodes: Seq<CurvePoint>, geometry: PayoffGeometry) -> bool {
    (forall|spot: real|
        (#[trigger] any_zero(geometry.breakevens@, spot) <==> curve_domain(
            nodes,
            geometry.tail,
            spot,
        ) && curve_value(nodes, geometry.tail, spot) == 0.0real)) && (forall|spot: real| #[trigger]
        any_profit(geometry.profit_bands@, spot) <==> curve_domain(nodes, geometry.tail, spot)
            && curve_value(nodes, geometry.tail, spot) > 0.0real)
}

pub proof fn prove_geometry_signs(nodes: Seq<CurvePoint>, geometry: PayoffGeometry)
    requires
        nodes.len() > 0,
        sorted_curve(nodes),
        tail_valid(geometry.tail),
        geometry.breakevens@ =~= add_zero(
            prefix_zones(nodes, nodes.len() as int).0,
            ray_spec(nodes.last(), geometry.tail).zero,
        ),
        geometry.profit_bands@ =~= add_profit(
            prefix_zones(nodes, nodes.len() as int).1,
            ray_spec(nodes.last(), geometry.tail).profit,
        ),
    ensures
        geometry_signs(nodes, geometry),
{
    assert forall|spot: real| #[trigger]
        any_zero(geometry.breakevens@, spot) <==> curve_domain(nodes, geometry.tail, spot)
            && curve_value(nodes, geometry.tail, spot) == 0.0real by {
        curve_signs_at(nodes, geometry.tail, spot);
    }
    assert forall|spot: real| #[trigger]
        any_profit(geometry.profit_bands@, spot) <==> curve_domain(nodes, geometry.tail, spot)
            && curve_value(nodes, geometry.tail, spot) > 0.0real by {
        curve_signs_at(nodes, geometry.tail, spot);
    }
}

pub open spec fn loss_at(pnl: real) -> real {
    if pnl < 0.0real {
        -pnl
    } else {
        0.0real
    }
}

pub open spec fn bound_value(
    nodes: Seq<CurvePoint>,
    tail: TailSlope,
    profit: bool,
    spot: real,
) -> real {
    let pnl = curve_value(nodes, tail, spot);
    if profit {
        pnl
    } else {
        loss_at(pnl)
    }
}

pub open spec fn is_exact_bound(
    nodes: Seq<CurvePoint>,
    tail: TailSlope,
    profit: bool,
    bound: PayoffBound,
) -> bool {
    match bound {
        PayoffBound::Finite(value) => (forall|spot: real|
            curve_domain(nodes, tail, spot) ==> #[trigger] bound_value(nodes, tail, profit, spot)
                <= value as real) && (exists|spot: real|
            curve_domain(nodes, tail, spot) && #[trigger] bound_value(nodes, tail, profit, spot)
                == value as real),
        PayoffBound::Unbounded => forall|limit: real| #[trigger]
            exceeds(nodes, tail, profit, limit),
    }
}

pub open spec fn exceeds(
    nodes: Seq<CurvePoint>,
    tail: TailSlope,
    profit: bool,
    limit: real,
) -> bool {
    exists|spot: real|
        curve_domain(nodes, tail, spot) && #[trigger] bound_value(nodes, tail, profit, spot) > limit
}

proof fn edge_bounds(a: CurvePoint, b: CurvePoint, spot: real, min: Cash, max: Cash)
    requires
        a.spot < b.spot,
        on_edge(a, b, spot),
        min <= a.pnl <= max,
        min <= b.pnl <= max,
    ensures
        min as real <= interpolate(a, b, spot) <= max as real,
{
    let l = a.spot as real;
    let r = b.spot as real;
    let x = a.pnl as real;
    let y = b.pnl as real;
    let lo = min as real;
    let hi = max as real;
    let scaled = (r - spot) * x + (spot - l) * y;
    assert((r - l) * lo <= scaled <= (r - l) * hi) by (nonlinear_arith)
        requires
            l <= spot <= r,
            lo <= x <= hi,
            lo <= y <= hi,
            scaled == (r - spot) * x + (spot - l) * y,
    ;
    assert(lo <= scaled / (r - l) <= hi) by (nonlinear_arith)
        requires
            l < r,
            (r - l) * lo <= scaled <= (r - l) * hi,
    ;
}

proof fn finite_bound_at(nodes: Seq<CurvePoint>, tail: TailSlope, spot: real, min: Cash, max: Cash)
    requires
        nodes.len() > 0,
        sorted_curve(nodes),
        tail_valid(tail),
        extrema(nodes, nodes.len() as int, min, max),
        curve_domain(nodes, tail, spot),
    ensures
        !tail_sign(tail, true) ==> curve_value(nodes, tail, spot) <= max as real,
        !tail_sign(tail, false) ==> min as real <= curve_value(nodes, tail, spot),
{
    let n = nodes.len() as int;
    let last = nodes[n - 1];
    if spot < last.spot as real {
        all_edges_cover(nodes, n, spot);
        let i = choose|i: int|
            0 <= i && i + 1 < n && #[trigger] on_edge(nodes[i], nodes[i + 1], spot);
        edge_bounds(nodes[i], nodes[i + 1], spot, min, max);
        edge_agrees(nodes, tail, i, spot);
    } else if let TailSlope::Known { numerator, denominator } = tail {
        let delta = spot - last.spot as real;
        let s = numerator as real;
        let d = denominator as real;
        assert(s <= 0.0real ==> delta * s / d <= 0.0real) by (nonlinear_arith)
            requires
                delta >= 0.0real,
                d > 0.0real,
        ;
        assert(s >= 0.0real ==> delta * s / d >= 0.0real) by (nonlinear_arith)
            requires
                delta >= 0.0real,
                d > 0.0real,
        ;
    }
}

proof fn node_value(nodes: Seq<CurvePoint>, tail: TailSlope, i: int)
    requires
        0 <= i < nodes.len(),
        sorted_curve(nodes),
        tail_valid(tail),
    ensures
        curve_domain(nodes, tail, nodes[i].spot as real),
        curve_value(nodes, tail, nodes[i].spot as real) == nodes[i].pnl as real,
{
    node_order(nodes, 0, i);
    node_order(nodes, i, nodes.len() as int - 1);
    if i + 1 < nodes.len() {
        at_edge_end(nodes[i], nodes[i + 1]);
        edge_agrees(nodes, tail, i, nodes[i].spot as real);
    } else {
        at_ray_start(nodes[i], tail);
    }
}

spec fn real_magnitude(x: real) -> real {
    if x < 0.0real {
        -x
    } else {
        x
    }
}

proof fn unbounded_at(nodes: Seq<CurvePoint>, tail: TailSlope, profit: bool, limit: real)
    requires
        nodes.len() > 0,
        sorted_curve(nodes),
        tail_valid(tail),
        tail_sign(tail, profit),
    ensures
        exceeds(nodes, tail, profit, limit),
{
    let (numerator, denominator) = match tail {
        TailSlope::Known { numerator, denominator } => (numerator, denominator),
        TailSlope::Indeterminate => (0, 1),
    };
    let last = nodes.last();
    let y = last.pnl as real;
    let s = numerator as real;
    let d = denominator as real;
    let step = real_magnitude(limit) + real_magnitude(y) + 1.0real;
    let spot = last.spot as real + step * d;
    assert(step * d > 0.0real) by (nonlinear_arith)
        requires
            step > 0.0real,
            d > 0.0real,
    ;
    node_order(nodes, 0, nodes.len() as int - 1);
    assert(curve_domain(nodes, tail, spot));
    assert((step * d) * s / d == step * s) by (nonlinear_arith)
        requires
            d > 0.0real,
    ;
    assert(curve_value(nodes, tail, spot) == y + step * s);
    if profit {
        assert(y + step * s > limit) by (nonlinear_arith)
            requires
                s >= 1.0real,
                step > 0.0real,
                step + y > limit,
        ;
    } else {
        assert(-(y + step * s) > limit) by (nonlinear_arith)
            requires
                s <= -1.0real,
                step > 0.0real,
                step - y > limit,
        ;
    }
    assert(bound_value(nodes, tail, profit, spot) > limit);
}

pub proof fn prove_geometry_bounds(nodes: Seq<CurvePoint>, tail: TailSlope, min: Cash, max: Cash)
    requires
        nodes.len() > 0,
        sorted_curve(nodes),
        tail_valid(tail),
        extrema(nodes, nodes.len() as int, min, max),
    ensures
        is_exact_bound(nodes, tail, true, profit_bound(max, tail)),
        is_exact_bound(nodes, tail, false, loss_bound(min, tail)),
{
    if tail_sign(tail, true) {
        assert forall|limit: real| #[trigger] exceeds(nodes, tail, true, limit) by {
            unbounded_at(nodes, tail, true, limit);
        }
    } else {
        assert forall|spot: real| curve_domain(nodes, tail, spot) implies #[trigger] bound_value(
            nodes,
            tail,
            true,
            spot,
        ) <= max as real by {
            finite_bound_at(nodes, tail, spot, min, max);
        }
        let i = choose|i: int| 0 <= i < nodes.len() && #[trigger] nodes[i].pnl == max;
        node_value(nodes, tail, i);
        assert(bound_value(nodes, tail, true, nodes[i].spot as real) == max as real);
    }
    if tail_sign(tail, false) {
        assert forall|limit: real| #[trigger] exceeds(nodes, tail, false, limit) by {
            unbounded_at(nodes, tail, false, limit);
        }
    } else {
        assert forall|spot: real| curve_domain(nodes, tail, spot) implies #[trigger] bound_value(
            nodes,
            tail,
            false,
            spot,
        ) <= loss_at(min as real) by {
            finite_bound_at(nodes, tail, spot, min, max);
        }
        let i = choose|i: int| 0 <= i < nodes.len() && #[trigger] nodes[i].pnl == min;
        node_value(nodes, tail, i);
        assert(bound_value(nodes, tail, false, nodes[i].spot as real) == loss_at(min as real));
    }
}

/// At every nonnegative real spot the geometry's mathematical curve is the
/// original position payoff. Apply the geometry's sign and bounds guarantees
/// with this equality to reason directly about the position.
pub proof fn exact_curve_value_at(
    legs: Seq<PayoffLeg>,
    terms: PayoffTerms,
    nodes: Seq<CurvePoint>,
    numerator: i64,
    spot: real,
)
    requires
        nodes.len() > 0,
        nodes[0].spot == 0,
        sorted_curve(nodes),
        expiry_linear(legs, terms, nodes),
        numerator as int == tail_sum(legs, legs.len() as int, terms.stock_shares),
        spot >= 0.0real,
    ensures
        curve_domain(nodes, TailSlope::Known { numerator, denominator: 1 }, spot),
        curve_value(nodes, TailSlope::Known { numerator, denominator: 1 }, spot) == expiry_pnl(
            legs,
            terms,
            spot,
            legs.len() as int,
        ),
{
    let n = nodes.len() as int;
    if spot < nodes.last().spot as real {
        all_edges_cover(nodes, n, spot);
        let i = curve_edge(nodes, spot);
        assert(expiry_pnl(legs, terms, spot, legs.len() as int) == interpolate(
            nodes[i],
            nodes[i + 1],
            spot,
        ));
    } else {
        let x = spot - nodes.last().spot as real;
        let s = numerator as real;
        assert(x * s / 1.0real == s * x) by (nonlinear_arith);
        assert(expiry_pnl(legs, terms, spot, legs.len() as int) == nodes.last().pnl as real + s
            * x);
    }
}

} // verus!
