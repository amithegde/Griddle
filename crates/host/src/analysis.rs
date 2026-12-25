use std::collections::BTreeMap;

use axum::{Json, extract::State};
use griddle_api as api;
use griddle_core as core;
use griddle_pricing as pricing;

use crate::{Body, Failure, Host, Result, market, now, session::Session};

pub(crate) struct Ticket {
    pub api: api::OrderTicket,
    pub order_type: core::OrderType,
    pub strategy: api::StrategyType,
}

pub(crate) fn instruction(side: api::Instruction) -> core::Instruction {
    match side {
        api::Instruction::BuyToOpen => core::Instruction::BuyToOpen,
        api::Instruction::BuyToClose => core::Instruction::BuyToClose,
        api::Instruction::SellToOpen => core::Instruction::SellToOpen,
        api::Instruction::SellToClose => core::Instruction::SellToClose,
    }
}

macro_rules! strategy_map {
    ($value:expr, $from:ident, $to:ident, $single:ident) => {
        match $value {
            $from::Single => $to::$single,
            $from::Vertical => $to::Vertical,
            $from::Calendar => $to::Calendar,
            $from::Diagonal => $to::Diagonal,
            $from::Straddle => $to::Straddle,
            $from::Strangle => $to::Strangle,
            $from::DoubleDiagonal => $to::DoubleDiagonal,
            $from::IronCondor => $to::IronCondor,
            $from::UnbalancedIronCondor => $to::UnbalancedIronCondor,
            $from::Butterfly => $to::Butterfly,
            $from::UnbalancedButterfly => $to::UnbalancedButterfly,
            $from::Condor => $to::Condor,
            $from::UnbalancedCondor => $to::UnbalancedCondor,
            $from::Custom => $to::Custom,
        }
    };
}
pub(crate) use strategy_map;

pub(crate) fn leg_side(side: api::Instruction) -> core::PositionSide {
    if core::is_buy(instruction(side)) {
        core::PositionSide::Long
    } else {
        core::PositionSide::Short
    }
}

fn price_effect(effect: api::PriceEffect) -> core::PriceEffect {
    match effect {
        api::PriceEffect::Debit => core::PriceEffect::Debit,
        api::PriceEffect::Credit => core::PriceEffect::Credit,
        api::PriceEffect::Even => core::PriceEffect::Even,
    }
}

pub(crate) fn normalize(mut ticket: api::OrderTicket) -> Result<Ticket> {
    ticket.symbol = market::underlying(&ticket.symbol)?;
    if ticket.quantity == 0 || !(1..=4).contains(&ticket.legs.len()) {
        return Err(Failure::invalid(
            "Ticket requires a positive quantity and one to four legs",
        ));
    }
    let mut tick = 1;
    let mut legs = Vec::with_capacity(ticket.legs.len());
    for leg in &mut ticket.legs {
        let (symbol, parsed) = market::osi(&leg.symbol)?;
        if market::root_underlying(&market::root(parsed)) != ticket.symbol {
            return Err(Failure::invalid(
                "Option leg does not match the ticket underlying",
            ));
        }
        let info =
            core::root_info(parsed.root).map_err(|_| Failure::invalid("Invalid option root"))?;
        tick = tick.max(info.default_tick);
        leg.symbol = symbol;
        legs.push(core::OrderLeg {
            symbol: parsed,
            quantity: core::order_quantity(leg.quantity, ticket.quantity)
                .ok_or_else(|| Failure::invalid("Order quantity overflow"))?,
            instruction: instruction(leg.instruction),
        });
    }
    let effect = price_effect(ticket.limit.effect);
    let normalized = core::normalize_order(&legs, effect, ticket.limit.price, tick)
        .map_err(|_| Failure::invalid("Invalid order legs, price or direction"))?;
    ticket.quantity = normalized.units;
    for (leg, unit_leg) in ticket.legs.iter_mut().zip(&normalized.unit_legs) {
        leg.quantity = unit_leg.quantity;
    }
    ticket.limit.price = normalized.limit;
    let strategy = {
        use api::StrategyType;
        use core::Strategy;
        strategy_map!(normalized.strategy, Strategy, StrategyType, Single)
    };
    Ok(Ticket {
        api: ticket,
        order_type: normalized.order_type,
        strategy,
    })
}

pub(crate) fn classification_limit(legs: &[api::OrderLeg]) -> api::OrderLimit {
    let effect = if legs
        .iter()
        .any(|leg| core::is_buy(instruction(leg.instruction)))
    {
        api::PriceEffect::Debit
    } else {
        api::PriceEffect::Credit
    };
    api::OrderLimit {
        effect,
        price: 10_000,
    }
}

pub(crate) async fn analyze(
    State(host): State<Host>,
    Body(request): Body<api::AnalyzeRequest>,
) -> Result<Json<api::AnalyzeResponse>> {
    let iv_multiplier = request.iv_multiplier.unwrap_or(1.0);
    if !(0.5..=2.0).contains(&iv_multiplier) {
        return Err(Failure::invalid("IV multiplier must be from 0.5 to 2.0"));
    }
    if request
        .range
        .is_some_and(|range| range.low < 0 || range.high <= range.low)
    {
        return Err(Failure::invalid("Invalid spot range"));
    }
    let date = match (request.valuation_at, request.date_percent) {
        (at, None) => at.map(When::At),
        (None, Some(percent)) if (0.0..=100.0).contains(&percent) => Some(When::Percent(percent)),
        _ => return Err(Failure::invalid("Invalid valuation date")),
    };
    let span = match (request.range, request.range_percent) {
        (range, None) => range.map(Span::Bounds),
        (None, Some(percent)) if (0.5..=20.0).contains(&percent) => Some(Span::Percent(percent)),
        _ => return Err(Failure::invalid("Invalid spot range")),
    };
    let ticket = normalize(api::OrderTicket {
        symbol: request.symbol,
        quantity: request.quantity,
        time_in_force: api::TimeInForce::Day,
        limit: request
            .limit
            .clone()
            .unwrap_or_else(|| classification_limit(&request.legs)),
        legs: request.legs,
    })?;
    let requested = request.limit.is_some().then(|| ticket.api.limit.clone());
    let mut response = evaluate(
        &host.session(),
        &ticket,
        request.limit.is_some(),
        date,
        iv_multiplier,
        span,
        true,
    )
    .await?;
    response.limit_vs_mid = requested
        .zip(response.market.as_ref())
        .and_then(|(limit, market)| signed(&limit).checked_sub(signed(&market.mid)));
    Ok(Json(response))
}

/// Debit positive, credit negative.
fn signed(limit: &api::OrderLimit) -> i64 {
    match limit.effect {
        api::PriceEffect::Debit => limit.price,
        api::PriceEffect::Credit => -limit.price,
        api::PriceEffect::Even => 0,
    }
}

/// The projected curve's valuation date.
pub(crate) enum When {
    At(i64),
    /// From now (0) to the front expiry (100).
    Percent(f64),
}

/// The chart's spot range.
pub(crate) enum Span {
    Bounds(api::SpotRange),
    /// Either side of spot.
    Percent(f64),
}

struct Leg {
    core: core::PayoffLeg,
    model: pricing::OptionLeg,
    market_price: Option<i64>,
    midpoint: Option<i64>,
}

async fn legs(
    session: &Session,
    ticket: &Ticket,
    quotes: &BTreeMap<String, api::Quote>,
    as_of: i64,
) -> Result<Vec<Leg>> {
    let mut output = Vec::with_capacity(ticket.api.legs.len());
    let today = market::eastern_date(as_of).ok_or_else(Failure::internal)?;
    for leg in &ticket.api.legs {
        let (_, parsed) = market::osi(&leg.symbol)?;
        let info = core::root_info(parsed.root).map_err(|_| Failure::invalid("Invalid root"))?;
        let date =
            market::market_date(parsed.date).ok_or_else(|| Failure::invalid("Invalid expiry"))?;
        let close = if date >= today && (date == today || info.settlement == core::Settlement::Pm) {
            settlement_close(
                session.option_session(date, &market::root(parsed)).await,
                date == today,
            )?
        } else {
            None
        };
        let settlement = core::settlement_instant(parsed.date, info.settlement, close)
            .map_err(|_| Failure::invalid("Unsupported expiry instant"))?;
        let quote = quotes.get(&leg.symbol);
        let mid = quote.and_then(|quote| core::quote_midpoint(quote.bid, quote.ask));
        let mark = mid
            .or_else(|| quote.and_then(|quote| quote.mark))
            .filter(|mark| *mark > 0);
        output.push(Leg {
            core: core::PayoffLeg {
                strike: parsed.strike,
                right: parsed.right,
                side: leg_side(leg.instruction),
                quantity: core::order_quantity(leg.quantity, ticket.api.quantity)
                    .ok_or_else(|| Failure::invalid("Order quantity overflow"))?,
                multiplier: info.default_multiplier,
                settlement_at: settlement,
            },
            model: pricing::OptionLeg {
                side: if parsed.right == core::Right::Call {
                    pricing::Side::Call
                } else {
                    pricing::Side::Put
                },
                strike: parsed.strike,
                settlement_ms: settlement,
                quoted_iv: quote.and_then(|quote| quote.implied_volatility),
                mark: mark.map(points),
                american: info.exercise == core::ExerciseStyle::American,
            },
            midpoint: mid,
            market_price: mark,
        });
    }
    Ok(output)
}

fn settlement_close(session: market::OptionSession, required: bool) -> Result<Option<u16>> {
    use market::OptionSession::*;
    match session {
        Open(close) => Ok(close),
        Closed => Err(Failure::invalid(
            "An option expires on a closed trading day",
        )),
        Unavailable if required => Err(Failure::session_unavailable()),
        Unavailable => Ok(None),
    }
}

pub(crate) async fn evaluate(
    session: &Session,
    ticket: &Ticket,
    priced: bool,
    date: Option<When>,
    multiplier: f64,
    span: Option<Span>,
    chart: bool,
) -> Result<api::AnalyzeResponse> {
    let mut symbol_keys = vec![ticket.api.symbol.clone()];
    symbol_keys.extend(ticket.api.legs.iter().map(|leg| leg.symbol.clone()));
    let quotes: BTreeMap<_, _> = session
        .quote_data(&symbol_keys)
        .await
        .ok()
        .into_iter()
        .flat_map(|result| result.quotes)
        .map(|quote| (quote.symbol.clone(), quote))
        .collect();
    let as_of = now();
    let legs = legs(session, ticket, &quotes, as_of).await?;
    let front = legs
        .iter()
        .map(|leg| leg.core.settlement_at)
        .min()
        .ok_or_else(Failure::internal)?;
    let mixed = legs.iter().any(|leg| leg.core.settlement_at != front);
    let domain: Vec<_> = legs.iter().map(|leg| leg.core).collect();
    let entry = if priced {
        let multiplier = legs[0].core.multiplier;
        legs.iter()
            .all(|leg| leg.core.multiplier == multiplier)
            .then(|| {
                core::entry_cash(
                    ticket.api.limit.price,
                    ticket.api.quantity,
                    multiplier,
                    price_effect(ticket.api.limit.effect),
                )
            })
            .transpose()
    } else {
        legs.iter()
            .map(|leg| leg.market_price)
            .collect::<Option<Vec<_>>>()
            .map(|marks| {
                core::payoff_at(
                    &domain,
                    core::PayoffTerms {
                        stock_shares: 0,
                        fees: 0,
                        entry_debit: 0,
                    },
                    0,
                    core::Values::Quantized(&marks),
                )
            })
            .transpose()
    }
    .map_err(|_| Failure::invalid("Order cost exceeds supported range"))?;
    let terms = entry.map(|entry_debit| core::PayoffTerms {
        stock_shares: 0,
        fees: 0,
        entry_debit,
    });
    let models: Vec<_> = legs.iter().map(|leg| leg.model).collect();
    let spot = quotes.get(&ticket.api.symbol).and_then(|quote| quote.price);
    let valuation = date.map(|date| match date {
        When::At(at) => at,
        When::Percent(percent) => as_of + ((front - as_of).max(0) as f64 * percent / 100.0) as i64,
    });
    let range = span.and_then(|span| match span {
        Span::Bounds(range) => Some(range),
        Span::Percent(percent) => spot.map(|spot| api::SpotRange {
            low: (spot as f64 * (1.0 - percent / 100.0)).round() as i64,
            high: (spot as f64 * (1.0 + percent / 100.0)).round() as i64,
        }),
    });
    let front_years = pricing::years_to_expiry(as_of, front);
    let pairs = parity_pairs(&legs, front);
    let rates = pricing::select_rates(
        None,
        models.iter().any(|leg| leg.american),
        spot.map_or(0.0, points),
        front_years,
        &pairs,
    )
    .ok_or_else(Failure::internal)?;
    let volatilities = spot
        .map(|spot| pricing::select_volatilities(&models, spot, as_of, rates))
        .unwrap_or_else(|| vec![None; models.len()]);
    let average_iv_bps = volatilities
        .iter()
        .copied()
        .collect::<Option<Vec<_>>>()
        .and_then(|vols| {
            market::whole_u32(
                (vols.iter().map(|vol| vol.value).sum::<f64>() * multiplier * 10_000.0
                    / vols.len() as f64)
                    .round(),
            )
        });
    let strikes: Vec<_> = domain.iter().map(|leg| leg.strike).collect();
    let dates = pricing::CurveDates::new(as_of, front, valuation);
    let geometry = match (terms, mixed) {
        (Some(terms), false) => {
            let curve = core::expiry_curve(&domain, terms)
                .map_err(|_| Failure::invalid("Payoff exceeds supported range"))?;
            Some(core::curve_geometry(&curve.nodes, curve.tail).map_err(|_| Failure::internal())?)
        }
        (Some(terms), true) => {
            let atm_legs: Vec<_> = models
                .iter()
                .copied()
                .zip(volatilities.iter().copied())
                .collect();
            let grid = spot.and_then(|spot| {
                let atm = pricing::atm_volatility(spot, as_of, &atm_legs).map(|iv| iv * multiplier);
                pricing::mixed_expiry_grid(spot, &strikes, front_years, atm)
            });
            grid.zip(dates).and_then(|(spots, dates)| {
                let columns = values(&models, &volatilities, &spots, dates, rates, multiplier);
                let option_prices: Vec<Vec<i64>> = (0..spots.len())
                    .map(|index| {
                        columns
                            .iter()
                            .map(|leg| leg[index].front_expiry)
                            .collect::<Option<Vec<_>>>()
                    })
                    .collect::<Option<Vec<_>>>()?;
                let samples: Vec<_> = spots
                    .into_iter()
                    .zip(&option_prices)
                    .map(|(spot, values)| core::Sample { spot, values })
                    .collect();
                let nodes = core::aggregate_samples(&domain, terms, &samples).ok()?;
                let tail = core::expiry_tail(&domain, 0).ok()?;
                core::curve_geometry(
                    &nodes,
                    core::TailSlope::Known {
                        numerator: tail,
                        denominator: 1,
                    },
                )
                .ok()
            })
        }
        _ => None,
    };
    let breakevens = geometry.as_ref().map(|geometry| {
        let mut zeros: Vec<_> = geometry.breakevens.iter().filter_map(zero).collect();
        zeros.dedup();
        zeros
    });
    let mut curves = Vec::new();
    if chart {
        let mut extras = strikes;
        if let Some(zeros) = &breakevens {
            for item in zeros {
                match item {
                    api::Breakeven::Point { spot } => extras.push(*spot),
                    api::Breakeven::Interval { low, high } => {
                        extras.push(*low);
                        extras.extend(*high);
                    }
                }
            }
        }
        if let (Some(dates), Some(spot)) = (dates, spot) {
            for (leg, vol) in models.iter().zip(&volatilities) {
                if let Some(vol) = vol {
                    for at in [as_of, dates.projected_ms(), front] {
                        let model = pricing::Valuation {
                            side: leg.side,
                            spot: points(spot),
                            strike: points(leg.strike),
                            years: pricing::years_to_expiry(at, leg.settlement_ms),
                            rates,
                        };
                        extras.extend(
                            pricing::transition_spots(model, vol.value * multiplier)
                                .unwrap_or_default(),
                        );
                    }
                }
            }
        }
        let grid = match range {
            Some(range) => range_grid(range, &extras, spot),
            None => spot
                .and_then(|spot| pricing::chart_grid(spot, 0.12, &extras))
                .unwrap_or_else(|| {
                    let mut points: Vec<_> =
                        domain.iter().map(|leg| leg.strike).chain([0]).collect();
                    points.sort_unstable();
                    points.dedup();
                    points
                }),
        };
        if let Some(dates) = dates {
            let columns = values(&models, &volatilities, &grid, dates, rates, multiplier);
            for (kind, at) in [
                (api::CurveKind::Current, as_of),
                (api::CurveKind::Projected, dates.projected_ms()),
                (api::CurveKind::FrontExpiry, front),
            ] {
                curves.push(api::PayoffCurve {
                    kind,
                    valuation_at: at,
                    estimated: models.iter().any(|leg| leg.settlement_ms > at),
                    points: grid
                        .iter()
                        .enumerate()
                        .map(|(index, &spot)| {
                            let pnl = terms
                                .and_then(|terms| {
                                    let values: Vec<_> = columns
                                        .iter()
                                        .map(|leg| match kind {
                                            api::CurveKind::Current => leg[index].current,
                                            api::CurveKind::Projected => leg[index].projected,
                                            api::CurveKind::FrontExpiry => leg[index].front_expiry,
                                        })
                                        .collect::<Option<_>>()?;
                                    core::payoff_at(
                                        &domain,
                                        terms,
                                        spot,
                                        core::Values::Quantized(&values),
                                    )
                                    .ok()
                                })
                                .map(core::cash_to_cents);
                            api::CurvePoint {
                                spot,
                                profit_loss_cents: pnl,
                            }
                        })
                        .collect(),
                });
            }
        } else if !mixed {
            curves.push(api::PayoffCurve {
                kind: api::CurveKind::FrontExpiry,
                valuation_at: front,
                estimated: false,
                points: grid
                    .into_iter()
                    .map(|spot| api::CurvePoint {
                        spot,
                        profit_loss_cents: terms
                            .and_then(|terms| {
                                core::payoff_at(&domain, terms, spot, core::Values::Intrinsic).ok()
                            })
                            .map(core::cash_to_cents),
                    })
                    .collect(),
            });
        }
    }
    Ok(api::AnalyzeResponse {
        as_of: Some(as_of),
        front_expiry_at: Some(front),
        strategy_type: Some(ticket.strategy),
        net_debit_cents: entry.map(core::cash_to_cents),
        max_profit: geometry
            .as_ref()
            .and_then(|item| core::bound_to_cents(item.max_profit).ok())
            .map(api_bound),
        max_loss: geometry
            .as_ref()
            .and_then(|item| core::bound_to_cents(item.max_loss).ok())
            .map(api_bound),
        breakevens,
        curves,
        estimated: mixed,
        average_iv_bps,
        market: package_market(&ticket.api, &quotes),
        limit_vs_mid: None,
    })
}

fn package_market(
    ticket: &api::OrderTicket,
    quotes: &BTreeMap<String, api::Quote>,
) -> Option<api::PackageMarket> {
    let mut natural = Vec::with_capacity(ticket.legs.len());
    let mut passive = Vec::with_capacity(ticket.legs.len());
    for leg in &ticket.legs {
        let quote = quotes.get(&leg.symbol)?;
        if matches!(
            quote.feed,
            api::FeedStatus::Stale | api::FeedStatus::Offline
        ) {
            return None;
        }
        let (bid, ask) = (quote.bid?, quote.ask?);
        core::quote_midpoint(Some(bid), Some(ask))?;
        let side = leg_side(leg.instruction);
        let (natural_price, passive_price) = if side == core::PositionSide::Long {
            (ask, bid)
        } else {
            (bid, ask)
        };
        natural.push(core::PriceFill {
            price: natural_price,
            quantity: leg.quantity,
            side,
        });
        passive.push(core::PriceFill {
            price: passive_price,
            quantity: leg.quantity,
            side,
        });
    }
    let limit = |signed: api::Price| -> Option<api::OrderLimit> {
        let effect = match signed.cmp(&0) {
            std::cmp::Ordering::Greater => api::PriceEffect::Debit,
            std::cmp::Ordering::Less => api::PriceEffect::Credit,
            std::cmp::Ordering::Equal => api::PriceEffect::Even,
        };
        Some(api::OrderLimit {
            effect,
            price: signed.checked_abs()?,
        })
    };
    let natural_signed = core::net_package_price(&natural).ok()?;
    let passive = core::net_package_price(&passive).ok()?;
    let natural = limit(natural_signed)?;
    let mid = limit(core::package_midpoint(natural_signed, passive).ok()?)?;
    let passive = limit(passive)?;
    // Credits are quoted with the larger amount as the ask.
    let (bid, ask) = if mid.effect == api::PriceEffect::Credit {
        (natural.clone(), passive.clone())
    } else {
        (passive.clone(), natural.clone())
    };
    Some(api::PackageMarket {
        natural,
        mid,
        passive,
        bid,
        ask,
    })
}

fn values(
    models: &[pricing::OptionLeg],
    vols: &[Option<pricing::Volatility>],
    spots: &[i64],
    dates: pricing::CurveDates,
    rates: pricing::Rates,
    multiplier: f64,
) -> Vec<Vec<pricing::LegValues>> {
    models
        .iter()
        .zip(vols)
        .map(|(&leg, &iv)| pricing::leg_values(leg, spots, dates, rates, iv, multiplier))
        .collect()
}

fn points(ticks: i64) -> f64 {
    ticks as f64 / 10_000.0
}

fn parity_pairs(legs: &[Leg], front: i64) -> Vec<pricing::ParityPair> {
    legs.iter()
        .filter(|leg| leg.core.settlement_at == front && leg.core.right == core::Right::Call)
        .filter_map(|call| {
            let put = legs.iter().find(|put| {
                put.core.settlement_at == front
                    && put.core.strike == call.core.strike
                    && put.core.right == core::Right::Put
            })?;
            Some(pricing::ParityPair {
                strike: points(call.core.strike),
                call_mid: points(call.midpoint?),
                put_mid: points(put.midpoint?),
            })
        })
        .collect()
}

fn api_bound(cents: Option<api::MoneyCents>) -> api::PayoffBound {
    match cents {
        Some(cents) => api::PayoffBound::Finite { cents },
        None => api::PayoffBound::Unbounded,
    }
}

fn zero(span: &core::ZeroSpan) -> Option<api::Breakeven> {
    let low = core::round_spot(span.low)?;
    match span.high {
        Some(high) if high == span.low => Some(api::Breakeven::Point { spot: low }),
        Some(high) => Some(api::Breakeven::Interval {
            low,
            high: Some(core::round_spot(high)?),
        }),
        None => Some(api::Breakeven::Interval { low, high: None }),
    }
}

fn range_grid(range: api::SpotRange, extra: &[i64], spot: Option<i64>) -> Vec<i64> {
    let low = i128::from(range.low);
    let width = i128::from(range.high) - low;
    let mut output: Vec<_> = (0..400).map(|i| (low + width * i / 399) as i64).collect();
    output.extend(
        extra
            .iter()
            .copied()
            .chain(spot)
            .filter(|point| (range.low..=range.high).contains(point)),
    );
    output.sort_unstable();
    output.dedup();
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;

    #[test]
    fn expiration_day_preview_distinguishes_unavailable_and_closed_sessions() {
        use market::OptionSession::*;
        assert_eq!(
            settlement_close(Unavailable, true).unwrap_err().0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            settlement_close(Closed, true).unwrap_err().0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            settlement_close(Open(Some(13 * 60)), true).unwrap(),
            Some(13 * 60)
        );
    }
}
