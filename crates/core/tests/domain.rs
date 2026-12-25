use griddle_core::*;

#[test]
fn accounting_and_quote_boundaries() {
    assert_eq!(cash_difference(i64::MIN, 1), None);
    assert_eq!(cash_total(&[i64::MAX, 1, -1]), None);
    assert_eq!(cash_total(&[i64::MAX, -1, 1]), Some(i64::MAX));
    assert_eq!(order_quantity(u32::MAX, 2), None);
    assert_eq!(net_position_quantity(0, u32::MAX), -i64::from(u32::MAX));
    assert_eq!(
        quote_midpoint(Some(i64::MAX - 1), Some(i64::MAX)),
        Some(i64::MAX - 1)
    );
    assert_eq!(quote_midpoint(None, Some(1)), None);
    assert_eq!(package_midpoint(-3, -2), Ok(-3));
    assert_eq!(package_midpoint(i64::MAX, i64::MAX), Ok(i64::MAX));
    assert!(!limit_far_from_mid(3, 2, true, 5));
    assert!(limit_far_from_mid(4, 2, true, 5));
    assert_eq!(
        round_spot(RationalSpot {
            numerator: i128::MIN,
            denominator: 1
        }),
        None
    );
    assert_eq!(
        round_spot(RationalSpot {
            numerator: -3,
            denominator: 2
        }),
        Some(-2)
    );
    assert_eq!(
        round_spot(RationalSpot {
            numerator: 1,
            denominator: 0
        }),
        None
    );
}

const SPXW: [u8; 6] = *b"SPXW  ";
const ZERO: PayoffTerms = PayoffTerms {
    stock_shares: 0,
    entry_debit: 0,
    fees: 0,
};

fn date(year: u16, month: u8, day: u8) -> Date {
    Date { year, month, day }
}

fn leg(strike: i64, right: Right, side: PositionSide, quantity: u32) -> PayoffLeg {
    PayoffLeg {
        strike: strike * 10_000,
        right,
        side,
        quantity,
        multiplier: 100,
        settlement_at: 1,
    }
}

fn position_geometry(legs: &[PayoffLeg], terms: PayoffTerms) -> PayoffGeometry {
    let curve = expiry_curve(legs, terms).unwrap();
    curve_geometry(&curve.nodes, curve.tail).unwrap()
}

fn assert_spot(value: RationalSpot, fixed_price: i128) {
    assert!(value.denominator > 0);
    assert_eq!(value.numerator, fixed_price * value.denominator);
}

fn assert_root(span: ZeroSpan, price: i128) {
    assert_spot(span.low, price);
    assert_eq!(span.high, Some(span.low));
}

#[test]
fn osi_compact_padded_and_halfway() {
    let padded = b"SPXW  261231P06900000";
    let symbol = parse_osi(padded).unwrap();
    assert_eq!(symbol.root, SPXW);
    assert_eq!(symbol.date, date(2026, 12, 31));
    assert_eq!(symbol.right, Right::Put);
    assert_eq!(symbol.strike, 69_000_000);
    assert_eq!(parse_osi(b"SPXW261231P06900000"), Ok(symbol));
    assert_eq!(format_osi(symbol).as_ref(), Ok(padded));
    let rounded = format_osi(OptionSymbol {
        strike: symbol.strike + 5,
        ..symbol
    })
    .unwrap();
    assert_eq!(parse_osi(&rounded).unwrap().strike, symbol.strike + 10);
    assert_eq!(
        parse_osi(b"SPXW  260229P06900000"),
        Err(SymbolError::InvalidDate)
    );
    assert_eq!(
        parse_osi(b"SPXW 261231P06900000"),
        Err(SymbolError::InvalidRoot)
    );
    assert_eq!(
        format_osi(OptionSymbol {
            strike: 999_999_995,
            ..symbol
        }),
        Err(SymbolError::InvalidStrike)
    );
}

#[test]
fn settlement_fixtures_and_dst_boundaries() {
    assert_eq!(root_info(*b"SPX   ").unwrap().settlement, Settlement::Am);
    assert_eq!(root_info(SPXW).unwrap().settlement, Settlement::Pm);
    assert_eq!(
        root_info(*b"OEX   ").unwrap().exercise,
        ExerciseStyle::American
    );
    assert_eq!(root_info(*b"NANOS ").unwrap().default_multiplier, 1);
    assert_eq!(root_info(*b"SPY   ").unwrap().default_tick, 100);
    let as_of = 1_798_135_200_000;
    let pm = settlement_instant(date(2026, 12, 31), Settlement::Pm, None).unwrap();
    let am = settlement_instant(date(2027, 1, 15), Settlement::Am, None).unwrap();
    assert_eq!(pm - as_of, 615_600_000);
    assert_eq!(am - as_of, 1_888_200_000);
    let march_before = settlement_instant(date(2027, 3, 12), Settlement::Pm, None).unwrap();
    let march_after = settlement_instant(date(2027, 3, 19), Settlement::Pm, None).unwrap();
    assert_eq!(march_after - march_before, 601_200_000);
    let fall_before = settlement_instant(date(2027, 11, 5), Settlement::Pm, None).unwrap();
    let fall_after = settlement_instant(date(2027, 11, 8), Settlement::Pm, None).unwrap();
    assert_eq!(fall_after - fall_before, 3 * 86_400_000 + 3_600_000);
    assert_eq!(
        settlement_instant(date(2026, 12, 31), Settlement::Pm, Some(780)),
        Ok(pm - 10_800_000)
    );
    assert_eq!(
        settlement_instant(date(2026, 12, 31), Settlement::Pm, Some(300)),
        Err(SymbolError::InvalidClose)
    );
}

fn order_leg(strike: i64, right: Right, quantity: u32, instruction: Instruction) -> OrderLeg {
    OrderLeg {
        symbol: OptionSymbol {
            root: SPXW,
            date: date(2026, 12, 31),
            right,
            strike: strike * 10_000,
        },
        quantity,
        instruction,
    }
}

#[test]
fn normalizes_classification_ratios_and_tick_without_reordering_execution_legs() {
    let legs = [
        order_leg(7450, Right::Call, 6, Instruction::BuyToOpen),
        order_leg(7330, Right::Put, 4, Instruction::SellToOpen),
        order_leg(7300, Right::Put, 4, Instruction::BuyToOpen),
        order_leg(7420, Right::Call, 6, Instruction::SellToOpen),
    ];
    let order = normalize_order(&legs, PriceEffect::Credit, 93_901, 500).unwrap();
    assert_eq!(order.strategy, Strategy::UnbalancedIronCondor);
    assert_eq!(order.units, 2);
    assert_eq!(order.order_type, OrderType::NetCredit);
    assert_eq!(order.limit, 94_000);
    assert_eq!(
        order
            .unit_legs
            .into_iter()
            .map(|leg| leg.quantity)
            .collect::<Vec<_>>(),
        [3, 2, 2, 3]
    );
    assert_eq!(
        normalize_order(&legs[..1], PriceEffect::Credit, 500, 500),
        Err(OrderError::InvalidLimit)
    );
    assert_eq!(
        normalize_order(&legs[..1], PriceEffect::Debit, 499, 500),
        Err(OrderError::InvalidLimit)
    );
    assert_eq!(
        normalize_order(&[legs[0], legs[0]], PriceEffect::Debit, 500, 500),
        Err(OrderError::DuplicateLeg)
    );
    assert_eq!(round_to_tick(i64::MAX, 10, true), Err(OrderError::Overflow));
}

#[test]
fn normalized_limits_keep_the_requested_debit_cap_and_credit_floor() {
    let buy = order_leg(100, Right::Call, 1, Instruction::BuyToOpen);
    let sell = order_leg(100, Right::Call, 1, Instruction::SellToOpen);
    let tick = 500;
    for (price, debit, credit) in [
        (4_999, 4_500, 5_000),
        (5_000, 5_000, 5_000),
        (5_001, 5_000, 5_500),
    ] {
        let buy = normalize_order(&[buy], PriceEffect::Debit, price, tick).unwrap();
        let sell = normalize_order(&[sell], PriceEffect::Credit, price, tick).unwrap();
        assert_eq!(buy.limit, debit);
        assert_eq!(sell.limit, credit);
    }
}

#[test]
fn claim_and_reconcile_require_durable_state_and_spaced_absence() {
    assert_eq!(
        claim_preview(None, false, 1_000, 1_000, ExecutionMode::Live),
        Err(LifecycleError::Expired)
    );
    assert_eq!(
        claim_preview(None, true, 1_000, 100, ExecutionMode::Live),
        Err(LifecycleError::AlreadyClaimed)
    );
    assert_eq!(
        claim_preview(
            Some((false, Submission::Ready)),
            false,
            1_000,
            100,
            ExecutionMode::Live
        ),
        Err(LifecycleError::Conflict)
    );
    assert_eq!(
        claim_preview(
            Some((true, Submission::DryRun)),
            true,
            100,
            1_000,
            ExecutionMode::Live
        ),
        Ok(Claim::Replay(Submission::DryRun))
    );
    assert_eq!(
        claim_preview(
            Some((true, Submission::Ready)),
            true,
            1_000,
            100,
            ExecutionMode::Live
        ),
        Err(LifecycleError::AlreadyClaimed)
    );
    assert_eq!(
        begin_send(Submission::DryRun, 0),
        Err(LifecycleError::InvalidTransition)
    );
    let sending = begin_send(Submission::Ready, 0).unwrap();
    let unknown = record_outcome(sending, SendOutcome::Accepted(0)).unwrap();
    assert_eq!(
        begin_send(unknown, 500),
        Err(LifecycleError::InvalidTransition)
    );
    assert_eq!(
        reconcile(
            unknown,
            Reconciliation::CompleteNoMatch {
                scanned_at: 299_999
            }
        ),
        Ok(unknown)
    );
    let observed = reconcile(
        unknown,
        Reconciliation::CompleteNoMatch {
            scanned_at: 300_000,
        },
    )
    .unwrap();
    assert_eq!(
        reconcile(
            observed,
            Reconciliation::CompleteNoMatch {
                scanned_at: 599_999
            }
        ),
        Ok(observed)
    );
    assert_eq!(
        reconcile(
            observed,
            Reconciliation::CompleteNoMatch {
                scanned_at: 600_000
            }
        ),
        Ok(Submission::Absent)
    );
    assert_eq!(
        reconcile(observed, Reconciliation::Inconclusive),
        Ok(unknown)
    );
    assert_eq!(
        reconcile(unknown, Reconciliation::UniqueMatch(33)),
        Ok(Submission::Accepted { broker_id: 33 })
    );
}

#[test]
fn iron_condor_fixture_with_and_without_fees() {
    use PositionSide::{Long, Short};
    use Right::{Call, Put};
    let legs = [
        leg(7300, Put, Long, 1),
        leg(7330, Put, Short, 1),
        leg(7420, Call, Short, 1),
        leg(7450, Call, Long, 1),
    ];
    let terms = PayoffTerms {
        entry_debit: -9_400_000,
        ..ZERO
    };
    for (spot, pnl) in [
        (73_000_000, -20_600_000),
        (73_206_000, 0),
        (73_784_400, 9_400_000),
        (74_500_000, -20_600_000),
    ] {
        assert_eq!(payoff_at(&legs, terms, spot, Values::Intrinsic), Ok(pnl));
    }
    let simple = position_geometry(&legs, terms);
    assert_eq!(simple.max_profit, PayoffBound::Finite(9_400_000));
    assert_eq!(simple.max_loss, PayoffBound::Finite(20_600_000));
    assert_eq!(simple.breakevens.len(), 2);
    assert_root(simple.breakevens[0], 73_206_000);
    assert_root(simple.breakevens[1], 74_294_000);
    assert_eq!(simple.profit_bands.len(), 1);
    assert!(!simple.profit_bands[0].includes_low);
    assert!(!simple.profit_bands[0].includes_high);
    let with_fees = position_geometry(
        &legs,
        PayoffTerms {
            fees: 52_800,
            ..terms
        },
    );
    assert_eq!(with_fees.max_profit, PayoffBound::Finite(9_347_200));
    assert_eq!(with_fees.max_loss, PayoffBound::Finite(20_652_800));
    assert_root(with_fees.breakevens[0], 73_206_528);
    assert_root(with_fees.breakevens[1], 74_293_472);
}

#[test]
fn call_ratio_fixture_unbounded_loss() {
    let legs = [
        leg(7400, Right::Call, PositionSide::Long, 1),
        leg(7450, Right::Call, PositionSide::Short, 2),
    ];
    let terms = PayoffTerms {
        entry_debit: -2_000_000,
        ..ZERO
    };
    assert_eq!(
        payoff_at(&legs, terms, 74_500_000, Values::Intrinsic),
        Ok(52_000_000)
    );
    assert_eq!(
        payoff_at(&legs, terms, 76_000_000, Values::Intrinsic),
        Ok(-98_000_000)
    );
    let geometry = position_geometry(&legs, terms);
    assert_eq!(geometry.max_profit, PayoffBound::Finite(52_000_000));
    assert_eq!(geometry.max_loss, PayoffBound::Unbounded);
    assert_eq!(geometry.breakevens.len(), 1);
    assert_root(geometry.breakevens[0], 75_020_000);
}

#[test]
fn curve_geometry_rejects_empty_negative_duplicate_and_descending_spots() {
    let point = |spot| CurvePoint { spot, pnl: 0 };
    for points in [
        vec![],
        vec![point(-1)],
        vec![point(0), point(0)],
        vec![point(4), point(3)],
    ] {
        assert_eq!(
            curve_geometry(&points, TailSlope::Indeterminate),
            Err(PayoffError::InvalidInput)
        );
    }
    assert!(curve_geometry(&[point(0), point(3)], TailSlope::Indeterminate).is_ok());
}

#[test]
fn expiry_curve_rejects_a_tail_slope_outside_cash_range() {
    let leg = PayoffLeg {
        multiplier: u32::MAX,
        ..leg(100, Right::Call, PositionSide::Long, u32::MAX)
    };
    assert_eq!(
        payoff_at(&[leg], ZERO, leg.strike, Values::Intrinsic),
        Ok(0)
    );
    assert_eq!(expiry_curve(&[leg], ZERO), Err(PayoffError::Overflow));
}

#[test]
fn host_money_math_preserves_units_sign_and_rounding() {
    assert_eq!(
        entry_cash(12_345, 3, 100, PriceEffect::Credit),
        Ok(-3_703_500)
    );
    assert_eq!(
        entry_cash(i64::MAX, 3, 100, PriceEffect::Debit),
        Err(PayoffError::Overflow)
    );
    assert_eq!(position_cash(150, -1, 1), Ok(-2));
    assert_eq!(position_cash(149, 1, 1), Ok(1));
    assert_eq!(
        position_cash(i64::MAX, i64::MIN, u32::MAX),
        Err(PayoffError::Overflow)
    );
    assert_eq!(
        bound_to_cents(PayoffBound::Finite(i128::from(i64::MIN))),
        Ok(Some(-92_233_720_368_547_758))
    );
    assert_eq!(bound_to_cents(PayoffBound::Unbounded), Ok(None));
    assert_eq!(
        bound_to_cents(PayoffBound::Finite(i128::MIN)),
        Err(PayoffError::Overflow)
    );
    let bought = PriceFill {
        price: 37,
        quantity: 3,
        side: PositionSide::Long,
    };
    let sold = PriceFill {
        price: 46,
        quantity: 3,
        side: PositionSide::Short,
    };
    assert_eq!(average_fill_price(&[bought, sold], 2), Ok(14));
    assert_eq!(
        average_fill_price(&[bought, sold], 0),
        Err(PayoffError::InvalidInput)
    );
}

#[test]
fn zero_intervals_and_fractional_crossings() {
    let leg = leg(5, Right::Call, PositionSide::Long, 1);
    let geometry = position_geometry(&[leg], ZERO);
    assert_eq!(geometry.breakevens.len(), 1);
    assert_spot(geometry.breakevens[0].low, 0);
    assert_spot(geometry.breakevens[0].high.unwrap(), 50_000);
    assert_eq!(geometry.profit_bands[0].high, None);
    let geometry = position_geometry(
        &[PayoffLeg {
            right: Right::Put,
            ..leg
        }],
        ZERO,
    );
    assert_eq!(
        geometry.breakevens,
        [ZeroSpan {
            low: RationalSpot {
                numerator: 50_000,
                denominator: 1
            },
            high: None
        }]
    );
    let nodes = [
        CurvePoint { spot: 0, pnl: -1 },
        CurvePoint { spot: 1, pnl: 2 },
    ];
    let geometry = curve_geometry(&nodes, TailSlope::Indeterminate).unwrap();
    let root = geometry.breakevens[0].low;
    assert_eq!(root.numerator * 3, root.denominator);
    assert_eq!(geometry.max_loss, PayoffBound::Finite(1));
    assert_eq!(geometry.max_profit, PayoffBound::Finite(2));
}

#[test]
fn quantized_mixed_expiry_and_untrusted_errors() {
    let front = leg(10, Right::Call, PositionSide::Short, 1);
    let far = PayoffLeg {
        side: PositionSide::Long,
        settlement_at: 2,
        ..front
    };
    let legs = [front, far];
    assert_eq!(expiry_curve(&legs, ZERO), Err(PayoffError::MixedExpiry));
    let samples = [
        Sample {
            spot: 50_000,
            values: &[10, 0],
        },
        Sample {
            spot: 100_000,
            values: &[10, 20],
        },
        Sample {
            spot: 150_000,
            values: &[30, 20],
        },
    ];
    let nodes = aggregate_samples(&legs, ZERO, &samples).unwrap();
    assert_eq!(
        nodes.iter().map(|point| point.pnl).collect::<Vec<_>>(),
        [-1_000, 1_000, -1_000]
    );
    let geometry = curve_geometry(
        &nodes,
        TailSlope::Known {
            numerator: 0,
            denominator: 1,
        },
    )
    .unwrap();
    assert_eq!(geometry.breakevens.len(), 2);
    assert_root(geometry.breakevens[0], 75_000);
    assert_root(geometry.breakevens[1], 125_000);
    assert_eq!(geometry.profit_bands.len(), 1);
    assert_eq!(
        aggregate_samples(&legs, ZERO, &[samples[1], samples[0]]),
        Err(PayoffError::InvalidInput)
    );
    assert_eq!(
        payoff_at(&legs, ZERO, 1, Values::Quantized(&[1])),
        Err(PayoffError::InvalidInput)
    );
    let huge = PayoffLeg {
        multiplier: u32::MAX,
        quantity: u32::MAX,
        ..far
    };
    assert_eq!(
        payoff_at(&[huge], ZERO, 1, Values::Quantized(&[i64::MAX])),
        Err(PayoffError::Overflow)
    );
}

#[test]
fn cents_round_away_from_zero_and_widen_before_conversion() {
    assert_eq!(cash_from_cents(-123), Ok(-12_300));
    assert_eq!(cash_from_cents(i64::MAX), Err(PayoffError::Overflow));
    assert_eq!(cash_to_cents(49), 0);
    assert_eq!(cash_to_cents(50), 1);
    assert_eq!(cash_to_cents(-49), 0);
    assert_eq!(cash_to_cents(-50), -1);
    assert_eq!(cash_to_cents(i64::MIN), -92_233_720_368_547_758);
}
