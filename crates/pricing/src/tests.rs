use super::*;
use crate::model::{DAYS_PER_YEAR, points, raw_price};

const FRONT_MS: i64 = 615_600_000;
const BACK_MS: i64 = FRONT_MS + 8 * 86_400_000;
const SPOT: i64 = 73_784_400;

fn near(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual} (tolerance {tolerance})"
    );
}

fn rates(risk_free: f64) -> Rates {
    Rates {
        risk_free,
        dividend: 0.0,
    }
}

fn leg(side: Side, strike: i64, settlement_ms: i64, quoted_iv: Option<f64>) -> OptionLeg {
    OptionLeg {
        side,
        strike: strike * POINT_SCALE,
        settlement_ms,
        quoted_iv,
        mark: None,
        mark_off_spot: false,
        american: false,
    }
}

#[test]
fn payoff_settlement_vectors() {
    for (elapsed, expected) in [
        (FRONT_MS, 0.019507603447794366),
        (1_888_200_000, 0.05983472519513535),
        (601_200_000, 0.019051285238489233),
        (0, 0.0),
        (-1, 0.0),
    ] {
        near(years_to_expiry(1, elapsed + 1), expected, 1e-15);
    }
    assert!(years_to_expiry(i64::MIN, i64::MAX) > 0.0);
}

#[test]
fn payoff_raw_european_vectors() {
    for (side, spot, strike, years, r, iv, expected) in [
        (
            Side::Call,
            7378.44,
            7405.0,
            7.0 / DAYS_PER_YEAR,
            0.0,
            0.10,
            28.910932534346557,
        ),
        (
            Side::Put,
            7378.44,
            7355.0,
            7.0 / DAYS_PER_YEAR,
            0.045,
            0.11,
            31.412800033466738,
        ),
        (Side::Put, 100.0, 100.0, 0.5, 0.05, 0.20, 4.419719780513873),
        (
            Side::Call,
            105.0,
            100.0,
            0.25,
            0.05,
            0.0,
            6.2422199506118545,
        ),
    ] {
        let valuation = Valuation {
            side,
            spot,
            strike,
            years,
            rates: rates(r),
        };
        near(raw_price(valuation, iv).unwrap(), expected, 1e-6);
        assert_eq!(black_scholes(valuation, iv), quantize(expected));
    }
}

#[test]
fn quantization_and_nonfinite_values() {
    assert_eq!(quantize(0.00005), Some(1));
    assert_eq!(quantize(-0.00005), Some(-1));
    assert_eq!(quantize(-0.000049), Some(0));
    assert_eq!(quantize(points(i64::MIN)), Some(i64::MIN));
    for invalid in [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        points(i64::MAX),
        f64::MAX,
    ] {
        assert_eq!(quantize(invalid), None);
    }
    near(normal_cdf(-10.0), 7.61985302416047e-24, 1e-36);
    near(normal_cdf(8.0), 0.9999999999999993, 1e-16);
    assert_eq!(normal_cdf(0.0), 0.5);

    let put = Valuation {
        side: Side::Put,
        spot: 0.0,
        strike: 100.0,
        years: 1.0,
        rates: rates(0.05),
    };
    assert_eq!(black_scholes(put, 0.2), quantize(100.0 * (-0.05_f64).exp()));
    assert_eq!(
        black_scholes(
            Valuation {
                side: Side::Call,
                ..put
            },
            0.2
        ),
        Some(0)
    );
    assert_eq!(
        black_scholes(
            Valuation {
                years: f64::NAN,
                ..put
            },
            0.2
        ),
        None
    );
    assert_eq!(
        black_scholes(
            Valuation {
                rates: rates(-10_000.0),
                ..put
            },
            0.2
        ),
        None
    );
    assert_eq!(black_scholes(put, f64::INFINITY), None);
    assert_eq!(
        black_scholes(
            Valuation {
                years: 0.0,
                strike: 1e16,
                ..put
            },
            0.2
        ),
        None
    );
}

#[test]
fn implied_volatility_bounds() {
    let valuation = Valuation {
        side: Side::Call,
        spot: 105.0,
        strike: 100.0,
        years: 1.0,
        rates: rates(0.0),
    };
    let low = raw_price(valuation, 0.0001).unwrap();
    let high = raw_price(valuation, 5.0).unwrap();
    assert_eq!(implied_volatility(valuation, low - 0.5e-6), Some(0.0001));
    assert_eq!(implied_volatility(valuation, low - 2e-6), None);
    assert_eq!(implied_volatility(valuation, high + 1e-10), None);
    near(implied_volatility(valuation, high).unwrap(), 5.0, 1e-13);
    assert_eq!(
        implied_volatility(
            Valuation {
                years: 0.0,
                ..valuation
            },
            low
        ),
        None
    );
    assert_eq!(implied_volatility(valuation, f64::NAN), None);
}

#[test]
fn rates_use_nearest_valid_parity_pair() {
    let near_pair = ParityPair {
        strike: 100.0,
        call_mid: 6.0,
        put_mid: 4.0,
    };
    let far_pair = ParityPair {
        strike: 95.0,
        ..near_pair
    };
    let invalid = ParityPair {
        strike: 101.0,
        call_mid: 0.0,
        ..near_pair
    };
    let pairs = [far_pair, invalid, near_pair];
    let expected = (100.0_f64 / 99.0).ln() / 0.25;
    near(carry_rate(101.0, 0.25, near_pair).unwrap(), expected, 1e-14);
    assert_eq!(carry_rate(101.0, 0.25, invalid), None);
    near(
        select_rates(None, false, 101.0, 0.25, &pairs)
            .unwrap()
            .risk_free,
        expected,
        1e-14,
    );
    assert_eq!(
        select_rates(None, true, 101.0, 0.25, &pairs),
        Some(rates(0.05))
    );
    assert_eq!(
        select_rates(Some(rates(-0.01)), true, 101.0, 0.25, &pairs),
        Some(rates(-0.01))
    );
    assert_eq!(
        select_rates(Some(rates(f64::INFINITY)), false, 101.0, 0.25, &pairs),
        None
    );
    assert_eq!(
        select_rates(None, false, 101.0, 0.25, &[invalid]),
        Some(Rates::default())
    );
}

#[test]
fn chain_parity_takes_the_median_of_the_nearest_pairs() {
    let (spot, years) = (100.0, 0.1);
    let pair = |strike: f64, rate: f64| ParityPair {
        strike,
        call_mid: 20.0 + spot - strike * (-rate * years).exp(),
        put_mid: 20.0,
    };
    let near_pairs = [
        pair(99.0, 0.04),
        pair(100.0, 0.09),
        pair(101.0, 0.041),
        pair(98.0, 0.0),
        pair(102.0, 0.042),
    ];
    let far = [pair(90.0, 0.08), pair(110.0, 0.08), pair(89.0, 0.08)];
    let pairs = [&far[..], &near_pairs].concat();
    near(chain_carry(spot, years, &pairs).unwrap(), 0.041, 1e-9);
    // Implausible near pairs are not passed over for a far one.
    let odd = [&far[..1], &near_pairs.map(|each| pair(each.strike, 0.2))].concat();
    assert_eq!(chain_carry(spot, years, &odd), None);
    assert_eq!(chain_carry(spot, 0.001, &pairs), None);
    assert_eq!(chain_carry(spot, years, &[]), None);
    assert_eq!(forward_rates(spot, years, rates(0.05), &[]), rates(0.05));
    let forward = forward_rates(spot, years, rates(0.05), &pairs);
    near(forward.risk_free - forward.dividend, 0.041, 1e-4);
}

#[test]
fn parity_carry_recovers_the_rate_at_a_long_horizon() {
    let price = |side, strike| {
        let valuation = Valuation {
            side,
            spot: 5000.0,
            strike,
            years: 3.0,
            rates: rates(0.045),
        };
        raw_price(valuation, 0.2).unwrap()
    };
    for strike in [4500.0, 5000.0, 5600.0] {
        let pair = ParityPair {
            strike,
            call_mid: price(Side::Call, strike),
            put_mid: price(Side::Put, strike),
        };
        near(carry_rate(5000.0, 3.0, pair).unwrap(), 0.045, 1e-9);
    }
}

#[test]
fn parity_carry_rejects_short_horizons_and_implausible_rates() {
    let spot = 7378.44;
    let pair = ParityPair {
        strike: spot,
        call_mid: 6.0,
        put_mid: 4.0,
    };
    for minutes in [10, 60] {
        let years = years_to_expiry(0, minutes * 60_000);
        assert_eq!(
            select_rates(None, false, spot, years, &[pair]),
            Some(Rates::default())
        );
        let mild_pair = ParityPair {
            call_mid: 4.001,
            ..pair
        };
        assert_eq!(carry_rate(spot, years, mild_pair), None);
    }
    let one_day = years_to_expiry(0, 86_400_000);
    near(
        carry_rate(spot, one_day, pair).unwrap(),
        -(-2.0_f64 / spot).ln_1p() / one_day,
        1e-14,
    );
    for rejected in [
        ParityPair {
            call_mid: 10.0,
            ..pair
        },
        ParityPair {
            put_mid: 10.0,
            ..pair
        },
    ] {
        assert_eq!(
            select_rates(None, false, spot, one_day, &[rejected]),
            Some(Rates::default())
        );
    }
}

#[test]
fn a_mark_sets_the_iv_unless_spot_has_moved_since() {
    let marked = OptionLeg {
        mark: Some(57.90),
        ..leg(Side::Call, 7380, BACK_MS, Some(0.2))
    };
    let select =
        |leg: OptionLeg| select_volatilities(&[leg], SPOT, 0, Rates::default())[0].unwrap();
    // The quoted IV would value it at far more than it trades for.
    let solved = select(marked);
    assert_eq!(solved.source, VolatilitySource::Solved);
    let value = leg_value(marked, SPOT, 0, Rates::default(), Some(solved), 1.0).unwrap();
    near(points(value), 57.90, 1e-4);

    let moved = OptionLeg {
        mark_off_spot: true,
        ..marked
    };
    assert_eq!(select(moved).source, VolatilitySource::Quoted);
    // Still better than another leg's.
    let unquoted = OptionLeg {
        quoted_iv: None,
        ..moved
    };
    assert_eq!(select(unquoted), solved);
}

#[test]
fn vol_provenance_and_unavailable_points() {
    let quote = leg(Side::Call, 7380, FRONT_MS, Some(0.2));
    let solved = OptionLeg {
        quoted_iv: Some(f64::NAN),
        mark: Some(30.40),
        ..quote
    };
    let peer = OptionLeg {
        quoted_iv: None,
        mark: Some(20_000.0),
        ..quote
    };
    let expired = OptionLeg {
        settlement_ms: 0,
        quoted_iv: Some(0.9),
        ..quote
    };
    let american = OptionLeg {
        american: true,
        ..peer
    };
    let vols = select_volatilities(
        &[quote, solved, peer, expired, american],
        SPOT,
        0,
        Rates::default(),
    );
    assert_eq!(
        vols[0],
        Some(Volatility {
            value: 0.2,
            source: VolatilitySource::Quoted
        })
    );
    assert_eq!(vols[1].unwrap().source, VolatilitySource::Solved);
    assert_eq!(vols[2].unwrap().source, VolatilitySource::Peer);
    near(
        vols[2].unwrap().value,
        (0.2 + vols[1].unwrap().value) / 2.0,
        1e-15,
    );
    assert_eq!(vols[3].unwrap().value, 0.9);
    assert_eq!(vols[4], vols[2]);
    assert_eq!(
        select_volatilities(&[peer, expired], SPOT, 0, Rates::default())[0],
        None
    );
    assert!(american.is_estimated_at(0));
    assert!(!american.is_estimated_at(FRONT_MS));
    let dates = CurveDates::new(0, FRONT_MS, Some(-24)).unwrap();
    assert_eq!(dates.projected_ms(), 0);
    assert_eq!(
        CurveDates::new(0, FRONT_MS, Some(BACK_MS))
            .unwrap()
            .projected_ms(),
        FRONT_MS
    );
    assert_eq!(CurveDates::new(1, 0, None), None);
    let halfway = CurveDates::new(0, 800, None).unwrap();
    assert_eq!((halfway.projected_ms(), halfway.later_ms()), (400, 700));
    let at_expiry = CurveDates::new(0, 800, Some(800)).unwrap();
    assert_eq!(at_expiry.later_ms(), 800);
    let values = leg_values(
        american,
        &[74_000_000, -1],
        dates,
        Rates::default(),
        None,
        1.0,
    );
    assert_eq!(
        values[0],
        LegValues {
            current: None,
            projected: None,
            later: None,
            front_expiry: Some(200_000)
        }
    );
    assert_eq!(values[1].front_expiry, None);
    assert_eq!(
        leg_values(quote, &[SPOT], dates, Rates::default(), vols[0], 3.1)[0].current,
        None
    );
}

#[test]
fn spot_grid_keeps_strikes_and_chart_injections() {
    let strikes = [73_550_000, 74_050_000, 74_050_000];
    let grid = mixed_expiry_grid(SPOT, &strikes, years_to_expiry(0, FRONT_MS), None).unwrap();
    assert_eq!(grid.len(), 602);
    assert_eq!(*grid.first().unwrap(), quantize(7378.44 * 0.98).unwrap());
    assert_eq!(*grid.last().unwrap(), quantize(7378.44 * 1.02).unwrap());
    assert!(
        strikes
            .iter()
            .all(|strike| grid.binary_search(strike).is_ok())
    );
    assert_eq!(mixed_expiry_grid(SPOT, &[], 0.1, None), None);
    assert_eq!(mixed_expiry_grid(i64::MAX, &[1], 0.1, Some(1.0)), None);
    let chart = chart_grid(88_000, 112_000, &[88_001, 90_000, 100_000, 200_000]).unwrap();
    assert_eq!(chart.first(), Some(&88_001));
    assert!(chart.contains(&100_000));
    assert!(chart.contains(&90_000));
    assert!(!chart.contains(&200_000));
    assert_eq!(chart_grid(5, 5, &[]), Some(vec![5]));
    assert_eq!(chart_grid(5, 4, &[]), None);
    let valuation = Valuation {
        side: Side::Call,
        spot: 100.0,
        strike: 100.0,
        years: 0.25,
        rates: Rates::default(),
    };
    let transitions = transition_spots(valuation, 0.2).unwrap();
    assert_eq!(transitions.len(), 11);
    assert_eq!(transitions[5], 1_000_000);
    assert_eq!(transitions[10], quantize(100.0 * 0.4_f64.exp()).unwrap());
    let iv = |value| {
        Some(Volatility {
            value,
            source: VolatilitySource::Quoted,
        })
    };
    let legs = [
        (leg(Side::Call, 7360, FRONT_MS, None), iv(0.1)),
        (leg(Side::Call, 7380, FRONT_MS + 43_200_000, None), iv(0.2)),
        (leg(Side::Call, 7378, FRONT_MS + 43_200_001, None), iv(0.3)),
    ];
    assert_eq!(atm_volatility(SPOT, 0, &legs), Some(0.2));
}

fn fixture_values(
    legs: &[OptionLeg],
    directions: &[i64],
    spot: f64,
    entry: f64,
    dates: CurveDates,
    rates: Rates,
    multiplier: f64,
) -> [f64; 3] {
    let vols = select_volatilities(legs, SPOT, 0, rates);
    let mut pnl = [-entry; 3];
    for ((&leg, vol), &direction) in legs.iter().zip(vols).zip(directions) {
        let values = leg_values(
            leg,
            &[quantize(spot).unwrap()],
            dates,
            rates,
            vol,
            multiplier,
        )[0];
        for (total, value) in
            pnl.iter_mut()
                .zip([values.current, values.projected, values.front_expiry])
        {
            *total += points(direction * value.unwrap());
        }
    }
    pnl
}

#[test]
fn payoff_modeled_calendar_vectors() {
    let mut legs = [
        leg(Side::Call, 7380, FRONT_MS, None),
        leg(Side::Call, 7380, BACK_MS, None),
    ];
    legs[0].mark = Some(30.40);
    legs[1].mark = Some(57.90);
    let vols = select_volatilities(&legs, SPOT, 0, Rates::default());
    near(vols[0].unwrap().value, 0.07581744137544505, 1e-6);
    near(vols[1].unwrap().value, 0.09794789967969023, 1e-6);
    let dates = CurveDates::new(0, FRONT_MS, None).unwrap();
    for (spot, current, front) in [
        (7300.0, -6.74342842, -13.58940526),
        (7378.44, 0.0, 14.39883411),
        (7380.0, 0.00581885, 15.17880703),
    ] {
        let actual = fixture_values(&legs, &[-1, 1], spot, 27.5, dates, Rates::default(), 1.0);
        near(actual[0], current, 0.002);
        near(actual[2], front, 0.002);
    }
}

#[test]
fn payoff_modeled_double_diagonal_vectors() {
    let legs = [
        leg(Side::Put, 7355, FRONT_MS, Some(0.11)),
        leg(Side::Call, 7405, FRONT_MS, Some(0.10)),
        leg(Side::Put, 7330, BACK_MS, Some(0.117179)),
        leg(Side::Call, 7430, BACK_MS, Some(0.116965)),
    ];
    let shape = [-1, -1, 1, 1];
    let dates = CurveDates::new(0, FRONT_MS, None).unwrap();
    let rates = rates(0.046195);
    for (spot, expected) in [
        (7280.0, [-11.07238077, -12.07988776, -20.46620323]),
        (7355.0, [2.54044612, 9.10172371, 31.92886858]),
        (7378.44, [4.02664753, 11.47792010, 31.30695147]),
        (7405.0, [3.83426689, 10.89627625, 34.42410594]),
        (7500.0, [-9.77879455, -11.18844481, -19.28721736]),
    ] {
        let actual = fixture_values(&legs, &shape, spot, 28.5, dates, rates, 1.0);
        for (value, expected) in actual.into_iter().zip(expected) {
            near(value, expected, 0.002);
        }
    }
    let zero_spot = fixture_values(&legs, &shape, 0.0, 28.5, dates, rates, 1.0);
    near(zero_spot[2], -60.91290249, 0.002);
    let projected = CurveDates::new(0, FRONT_MS, Some(442_800_000)).unwrap();
    let actual = fixture_values(&legs, &shape, 7378.44, 28.5, projected, rates, 1.5);
    for (value, expected) in actual
        .into_iter()
        .zip([29.74504120, 50.77092051, 79.72484125])
    {
        near(value, expected, 0.002);
    }
    let midpoint = fixture_values(&legs, &shape, 7378.44, 28.5, dates, rates, 1.5);
    assert_eq!([actual[0], actual[2]], [midpoint[0], midpoint[2]]);
    assert_ne!(actual[1], midpoint[1]);
}

#[test]
fn greeks_match_finite_differences_and_put_call_parity() {
    let rates = Rates {
        risk_free: 0.045,
        dividend: 0.013,
    };
    let base = |side| Valuation {
        side,
        spot: 100.0,
        strike: 103.0,
        years: 0.3,
        rates,
    };
    let volatility = 0.22;
    for side in [Side::Call, Side::Put] {
        let value = base(side);
        let actual = greeks(value, volatility).unwrap();
        let price = |spot: f64, years: f64, iv: f64, risk_free: f64| {
            raw_price(
                Valuation {
                    spot,
                    years,
                    rates: Rates { risk_free, ..rates },
                    ..value
                },
                iv,
            )
            .unwrap()
        };
        let (s, t, r, h) = (value.spot, value.years, rates.risk_free, 1e-4);
        let at = price(s, t, volatility, r);
        let (up, down) = (
            price(s + h, t, volatility, r),
            price(s - h, t, volatility, r),
        );
        near(actual.delta, (up - down) / (2.0 * h), 1e-7);
        near(actual.gamma, (up - 2.0 * at + down) / (h * h), 1e-5);
        let decay = (price(s, t - h, volatility, r) - price(s, t + h, volatility, r)) / (2.0 * h);
        near(actual.theta, decay / DAYS_PER_YEAR, 1e-8);
        let vega = (price(s, t, volatility + h, r) - price(s, t, volatility - h, r)) / (2.0 * h);
        near(actual.vega, vega / 100.0, 1e-7);
        let rho = (price(s, t, volatility, r + h) - price(s, t, volatility, r - h)) / (2.0 * h);
        near(actual.rho, rho / 100.0, 1e-7);
    }
    let call = greeks(base(Side::Call), volatility).unwrap();
    let put = greeks(base(Side::Put), volatility).unwrap();
    near(call.delta - put.delta, (-rates.dividend * 0.3).exp(), 1e-12);
    near(call.gamma, put.gamma, 1e-12);
}

#[test]
fn greeks_limits_and_invalid_inputs() {
    let value = |side, spot, years| Valuation {
        side,
        spot,
        strike: 100.0,
        years,
        rates: Rates::default(),
    };
    for (side, spot, delta) in [
        (Side::Call, 101.0, 1.0),
        (Side::Call, 100.0, 0.0),
        (Side::Put, 99.0, -1.0),
        (Side::Put, 101.0, 0.0),
    ] {
        for (years, iv) in [(0.0, 0.2), (0.5, 0.0)] {
            assert_eq!(
                greeks(value(side, spot, years), iv),
                Some(Greeks {
                    delta,
                    ..Greeks::default()
                })
            );
        }
    }
    assert_eq!(greeks(value(Side::Call, 0.0, 0.5), 0.2), None);
    assert_eq!(greeks(value(Side::Call, 100.0, -0.5), 0.2), None);
    assert_eq!(greeks(value(Side::Call, 100.0, 0.5), f64::NAN), None);
}

#[test]
fn flat_smile_probability_is_lognormal_and_complements_sum_to_one() {
    let rates = rates(0.04);
    let (spot, years, iv) = (100.0_f64, 0.25_f64, 0.2);
    let below = |strike: f64| {
        let d2 = ((spot / strike).ln() + (rates.risk_free - iv * iv / 2.0) * years)
            / (iv * years.sqrt());
        normal_cdf(-d2)
    };
    let smile = [(95.0, iv), (105.0, iv)];
    let chance = |bands: &[(f64, Option<f64>)], smile: &[(f64, f64)]| {
        profit_probability(bands, spot, years, rates, smile).unwrap()
    };
    let inside = chance(&[(90.0, Some(110.0))], &smile);
    near(inside, below(110.0) - below(90.0), 1e-12);
    near(
        chance(&[(90.0, Some(110.0))], &[(100.0, iv)]),
        inside,
        1e-12,
    );
    let outside = chance(&[(0.0, Some(90.0)), (110.0, None)], &smile);
    near(inside + outside, 1.0, 1e-12);
    let skewed = [(90.0, 0.3), (100.0, 0.22), (110.0, 0.18)];
    let sum = chance(&[(0.0, Some(97.0))], &skewed) + chance(&[(97.0, None)], &skewed);
    near(sum, 1.0, 1e-12);
    for (bands, spot, years, smile) in [
        (&[][..], 0.0, years, &smile[..]),
        (&[][..], spot, 0.0, &smile[..]),
        (&[][..], spot, years, &[][..]),
    ] {
        assert_eq!(profit_probability(bands, spot, years, rates, smile), None);
    }
}

#[test]
fn smile_probability_matches_the_put_price_slope() {
    let rates = rates(0.045);
    let (spot, years) = (100.0, 0.25);
    let put_slope = |volatility: &dyn Fn(f64) -> f64, strike: f64| {
        let put = |strike: f64| {
            let valuation = Valuation {
                side: Side::Put,
                spot,
                strike,
                years,
                rates,
            };
            raw_price(valuation, volatility(strike)).unwrap()
        };
        let h = 1e-4;
        (put(strike + h) - put(strike - h)) / (2.0 * h) * (rates.risk_free * years).exp()
    };
    let below = |smile: &[(f64, f64)], strike: f64| {
        profit_probability(&[(0.0, Some(strike))], spot, years, rates, smile).unwrap()
    };
    // Few strikes: linear between them and flat outside.
    let sparse = [(90.0, 0.30), (100.0, 0.22), (100.0, 0.24), (110.0, 0.18)];
    let volatility = |strike: f64| {
        if strike < 100.0 {
            0.30 - (strike.max(90.0) - 90.0) * 0.007
        } else {
            0.23 - (strike.min(110.0) - 100.0) * 0.005
        }
    };
    for strike in [80.0, 95.0, 104.0, 120.0] {
        near(below(&sparse, strike), put_slope(&volatility, strike), 1e-7);
    }
    // A whole chain, with alternating quote noise of 0.1 volatility points.
    let curve = |strike: f64| 0.22 - 0.002 * (strike - 100.0) + 0.00004 * (strike - 100.0).powi(2);
    let chain: Vec<_> = (120..=280)
        .map(|half| {
            let strike = f64::from(half) / 2.0;
            let noise = if half % 2 == 0 { 0.001 } else { -0.001 };
            (strike, curve(strike) + noise)
        })
        .collect();
    for strike in [75.0, 90.0, 100.0, 101.3, 125.0] {
        near(below(&chain, strike), put_slope(&curve, strike), 0.004);
    }
}

#[test]
fn close_strikes_with_uneven_ivs_do_not_make_a_skew() {
    let (spot, years) = (6000.0, 30.0 / 365.0);
    let bands = [(0.0, Some(5790.0)), (6205.0, None)];
    let chance =
        |smile: &[(f64, f64)]| profit_probability(&bands, spot, years, rates(0.0), smile).unwrap();
    let even = chance(&[(5995.0, 0.15), (6000.0, 0.15)]);
    assert!((0.3..0.6).contains(&even), "{even}");
    near(chance(&[(5995.0, 0.153), (6000.0, 0.15)]), even, 0.02);
    near(chance(&[(5995.0, 0.15), (6000.0, 0.153)]), even, 0.02);
}
