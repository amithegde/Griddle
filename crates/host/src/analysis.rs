use std::collections::{BTreeMap, BTreeSet};

use axum::{Json, extract::State};
use griddle_api as api;
use griddle_core as core;
use griddle_pricing as pricing;

use crate::{
    Body, Failure, Host, Result, market, market::points, now, session::Session, strip, table,
};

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
    if !ticket.is_stop() && ticket.stop_price.is_some() {
        return Err(Failure::invalid(
            "Only a stop order can specify a stop price",
        ));
    }
    let limit = if ticket.is_stop() {
        let Some(price) = ticket.stop_price.filter(|price| {
            *price > 0
                && price % tick == 0
                && ticket.limit.is_none()
                && ticket.legs.len() == 1
                && crate::trades::close_leg(ticket.legs[0].instruction)
        }) else {
            return Err(Failure::invalid(
                "A stop requires one closing option leg and a valid stop price",
            ));
        };
        api::OrderLimit {
            price,
            ..classification_limit(&ticket.legs)
        }
    } else {
        match (&ticket.limit, ticket.is_market()) {
            (Some(limit), false) => limit.clone(),
            (None, true) if ticket.time_in_force == api::TimeInForce::Day => {
                classification_limit(&ticket.legs)
            }
            (None, true) => {
                return Err(Failure::invalid(
                    "A market order must use Day time in force",
                ));
            }
            (Some(_), true) => {
                return Err(Failure::invalid(
                    "A market order cannot specify a limit price",
                ));
            }
            (None, false) => return Err(Failure::invalid("A limit order requires a limit price")),
        }
    };
    let normalized = core::normalize_order(&legs, price_effect(limit.effect), limit.price, tick)
        .map_err(|_| Failure::invalid("Invalid order legs, price or direction"))?;
    ticket.quantity = normalized.units;
    for (leg, unit_leg) in ticket.legs.iter_mut().zip(&normalized.unit_legs) {
        leg.quantity = unit_leg.quantity;
    }
    if let Some(limit) = &mut ticket.limit {
        limit.price = normalized.limit;
    }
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

/// The possible limit directions follow the instructions, independent of the
/// strategy name. Only a package with both sides can trade even.
fn limit_effects(legs: &[api::OrderLeg]) -> Vec<api::PriceEffect> {
    use api::PriceEffect::{Credit, Debit, Even};
    let buys = legs
        .iter()
        .filter(|leg| core::is_buy(instruction(leg.instruction)))
        .count();
    match buys {
        0 => vec![Credit],
        buys if buys == legs.len() => vec![Debit],
        _ => vec![Debit, Credit, Even],
    }
}

/// A one-sided order or an equal-ratio vertical has a direction even without
/// quotes. A calendar, diagonal, or other mixed package needs its net market.
fn direction_without_quotes(
    ticket: &Ticket,
    effects: &[api::PriceEffect],
) -> Option<api::PriceEffect> {
    use api::PriceEffect::{Credit, Debit};
    if let [effect] = effects {
        return Some(*effect);
    }
    let [first, second] = ticket.api.legs.as_slice() else {
        return None;
    };
    if ticket.strategy != api::StrategyType::Vertical {
        return None;
    }
    let (buy, sell) = if core::is_buy(instruction(first.instruction)) {
        (first, second)
    } else {
        (second, first)
    };
    let buy = market::osi(&buy.symbol).ok()?.1;
    let sell = market::osi(&sell.symbol).ok()?.1;
    let debit = match buy.right {
        core::Right::Call => buy.strike < sell.strike,
        core::Right::Put => buy.strike > sell.strike,
    };
    Some(if debit { Debit } else { Credit })
}

pub(crate) async fn analyze(
    State(host): State<Host>,
    Body(request): Body<api::AnalyzeRequest>,
) -> Result<Json<api::AnalyzeResponse>> {
    let mut options = scenario(
        request.iv_multiplier,
        request.date_percent,
        request.range_percent,
        request.table,
    )?;
    if let Some(at) = request.valuation_at {
        if options.date.is_some() {
            return Err(Failure::invalid("Invalid valuation date"));
        }
        options.date = Some(When::At(at));
    }
    if let Some(range) = request.range {
        if options.span.is_some() || range.low < 0 || range.high <= range.low {
            return Err(Failure::invalid("Invalid spot range"));
        }
        options.span = Some(Span::Bounds(range));
    }
    if request.limit.is_some() {
        options.cost = Cost::Ticket;
    }
    let ticket = normalize(api::OrderTicket {
        symbol: request.symbol,
        quantity: request.quantity,
        time_in_force: api::TimeInForce::Day,
        execution: None,
        stop_price: None,
        limit: Some(
            request
                .limit
                .clone()
                .unwrap_or_else(|| classification_limit(&request.legs)),
        ),
        legs: request.legs,
    })?;
    let mut response = evaluate(&host.session(), &ticket, options).await?;
    if request.limit.is_some() {
        response.limit_vs_mid = limit_vs_mid(&ticket, &response);
    }
    Ok(Json(response))
}

/// How far the ticket's limit is above the package's midpoint.
pub(crate) fn limit_vs_mid(ticket: &Ticket, value: &api::AnalyzeResponse) -> Option<i64> {
    let limit = signed(ticket.api.limit.as_ref()?);
    limit.checked_sub(signed(&value.market.as_ref()?.mid))
}

/// Checks a client's valuation choices. The cost is the legs' marks and the
/// chart is included until the caller says otherwise.
pub(crate) fn scenario(
    iv_multiplier: Option<f64>,
    date_percent: Option<f64>,
    range_percent: Option<f64>,
    table: Option<api::TableSize>,
) -> Result<Options> {
    let iv_multiplier = iv_multiplier.unwrap_or(1.0);
    if !pricing::IV_MULTIPLIERS.contains(&iv_multiplier) {
        return Err(Failure::invalid("IV multiplier must be from 0.1 to 3.0"));
    }
    if table.is_some_and(|size| {
        !(5..=41).contains(&size.rows) || size.rows % 2 == 0 || !(2..=16).contains(&size.columns)
    }) {
        return Err(Failure::invalid(
            "A table needs an odd number of rows from 5 to 41 and 2 to 16 columns",
        ));
    }
    if date_percent.is_some_and(|percent| !(0.0..=100.0).contains(&percent)) {
        return Err(Failure::invalid("Invalid valuation date"));
    }
    if range_percent.is_some_and(|percent| !(0.5..=20.0).contains(&percent)) {
        return Err(Failure::invalid("Invalid spot range"));
    }
    Ok(Options {
        cost: Cost::Marks,
        date: date_percent.map(When::Percent),
        iv_multiplier,
        span: range_percent.map(Span::Percent),
        table,
        chart: true,
    })
}

/// A position's net contracts as one package for [`evaluate`], with any number
/// of legs. `quantity` is positive for long. None without a contract or when a
/// quantity does not fit a leg.
pub(crate) fn holdings(symbol: &str, contracts: &[api::NetContract]) -> Option<Ticket> {
    let legs = contracts
        .iter()
        .map(|contract| {
            Some(api::OrderLeg {
                symbol: contract.symbol.clone(),
                quantity: u32::try_from(contract.quantity.unsigned_abs())
                    .ok()
                    .filter(|quantity| *quantity > 0)?,
                instruction: if contract.quantity > 0 {
                    api::Instruction::BuyToOpen
                } else {
                    api::Instruction::SellToOpen
                },
            })
        })
        .collect::<Option<Vec<_>>>()
        .filter(|legs| !legs.is_empty())?;
    let ticket = api::OrderTicket {
        symbol: symbol.to_owned(),
        quantity: 1,
        limit: None,
        execution: None,
        stop_price: None,
        time_in_force: api::TimeInForce::Day,
        legs,
    };
    // Up to four legs can form a named strategy.
    normalize(api::OrderTicket {
        limit: Some(classification_limit(&ticket.legs)),
        ..ticket.clone()
    })
    .ok()
    .or(Some(Ticket {
        api: ticket,
        order_type: core::OrderType::NetDebit,
        strategy: api::StrategyType::Custom,
    }))
}

/// A leg's price from its quote: the midpoint, else the mark.
pub(crate) fn leg_mark(quote: &api::Quote) -> Option<i64> {
    core::quote_midpoint(quote.bid, quote.ask)
        .or(quote.mark)
        .filter(|mark| *mark > 0)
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

/// What the legs cost to enter.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Cost {
    /// The legs' marks.
    Marks,
    /// The ticket's limit, or the executable side for a market order.
    Ticket,
    /// The ticket's terms, allowing an indicative estimate from stale option quotes.
    /// A market review with a stale package must be read-only.
    Review,
    /// Cash already paid (positive) or received. No profit is known without it.
    /// The legs are then holdings rather than an order, so the response has no
    /// package market or limit pricing.
    Paid(Option<core::Cash>),
}

/// What [`evaluate`] is asked to value.
pub(crate) struct Options {
    pub cost: Cost,
    /// The projected curve's date, midway to the front expiry by default.
    pub date: Option<When>,
    pub iv_multiplier: f64,
    /// The range is fitted to the position by default.
    pub span: Option<Span>,
    pub table: Option<api::TableSize>,
    /// Also model curves, the table, greeks and the chance of profit.
    pub chart: bool,
}

/// The requested spot range of the chart.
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
    clock: i64,
) -> Result<Vec<Leg>> {
    let mut output = Vec::with_capacity(ticket.api.legs.len());
    let spot_at = quotes
        .get(&ticket.api.symbol)
        .and_then(|quote| quote.quote_at);
    let today = market::eastern_date(clock).ok_or_else(Failure::internal)?;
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
        let mark = quote.and_then(leg_mark);
        let american = info.exercise == core::ExerciseStyle::American;
        let marked_at = quote.and_then(|quote| quote.quote_at);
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
                mark_off_spot: off_spot(marked_at, spot_at, american),
                american,
            },
            midpoint: mid,
            market_price: mark,
        });
    }
    Ok(output)
}

/// Whether spot may have moved between the two quotes. Shares trade on after
/// their options close, while an index stands still as its options trade on.
fn off_spot(marked_at: Option<i64>, spot_at: Option<i64>, american: bool) -> bool {
    let allowed = if american { 20 } else { 90 } * 60_000;
    marked_at
        .zip(spot_at)
        .is_some_and(|(marked, spot)| marked.abs_diff(spot) > allowed)
}

/// When the prices are from: the newest quote's time while the market is closed,
/// as a closing price does not decay overnight, and otherwise `clock`.
fn priced_at(clock: i64, front: i64, newest: Option<i64>) -> i64 {
    const LIVE: i64 = 20 * 60_000;
    const LONGEST_CLOSE: i64 = 5 * 86_400_000;
    newest
        .filter(|at| clock < front && (clock - LONGEST_CLOSE..clock - LIVE).contains(at))
        .unwrap_or(clock)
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

/// Values a ticket, or a position's net contracts as [`holdings`] gives them.
pub(crate) async fn evaluate(
    session: &Session,
    ticket: &Ticket,
    options: Options,
) -> Result<api::AnalyzeResponse> {
    let Options {
        cost,
        date,
        iv_multiplier: multiplier,
        span,
        table: table_size,
        chart,
    } = options;
    // Same-expiry payoffs are exact, so only modeled values need the chain. It is
    // read before the quotes, which must not age while it loads.
    let chain = if chart || expiries(&ticket.api) > 1 {
        session.front_chain(&ticket.api).await
    } else {
        None
    };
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
    let clock = now();
    let legs = legs(session, ticket, &quotes, clock).await?;
    let front = legs
        .iter()
        .map(|leg| leg.core.settlement_at)
        .min()
        .ok_or_else(Failure::internal)?;
    let as_of = priced_at(
        clock,
        front,
        quotes.values().filter_map(|quote| quote.quote_at).max(),
    );
    let mixed = legs.iter().any(|leg| leg.core.settlement_at != front);
    let domain: Vec<_> = legs.iter().map(|leg| leg.core).collect();
    let cash_multiplier = legs[0].core.multiplier;
    let cash_multiplier = legs
        .iter()
        .all(|leg| leg.core.multiplier == cash_multiplier)
        .then_some(cash_multiplier);
    let paid = matches!(cost, Cost::Paid(_));
    let market = (!paid)
        .then(|| package_market(&ticket.api, &quotes))
        .flatten();
    let cash_at = |limit: &api::OrderLimit| {
        cash_multiplier
            .map(|multiplier| {
                core::entry_cash(
                    limit.price,
                    ticket.api.quantity,
                    multiplier,
                    price_effect(limit.effect),
                )
            })
            .transpose()
    };
    let live_market = market.as_ref().filter(|_| {
        ticket.api.legs.iter().all(|leg| {
            quotes
                .get(&leg.symbol)
                .is_some_and(|quote| quote.feed == api::FeedStatus::Live)
        })
    });
    let priced = matches!(cost, Cost::Ticket | Cost::Review);
    let entry_price = if priced && ticket.api.is_market() {
        if cash_multiplier.is_none() {
            return Err(Failure::invalid(
                "A market spread requires the same contract multiplier on every leg",
            ));
        }
        let market = live_market
            .or_else(|| market.as_ref().filter(|market| cost == Cost::Review && market.stale))
            .ok_or_else(|| {
                Failure::invalid(
                    "Reviewing a market order requires live or stale bid and ask quotes for every leg",
                )
            })?;
        Some(&market.natural)
    } else {
        ticket.api.limit.as_ref().filter(|_| priced)
    };
    let entry = if ticket.api.is_stop() {
        // Its quote can inform the trigger warning, but provides no estimate of the future fill.
        Ok(None)
    } else if let Cost::Paid(cash) = cost {
        Ok(cash)
    } else if let Some(limit) = entry_price {
        cash_at(limit)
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
    let front_years = pricing::years_to_expiry(as_of, front);
    let american = models.iter().any(|leg| leg.american);
    let strip = chain.and_then(|chain| {
        let at = if as_of < clock { as_of } else { chain.read_at };
        strip::Strip::new(&chain, at, front, american)
    });
    let pairs = parity_pairs(&legs, front);
    let rates = pricing::select_rates(
        strip
            .as_ref()
            .and_then(|strip| strip.carry)
            .filter(|_| !american),
        american,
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
            let geometry =
                core::curve_geometry(&curve.nodes, curve.tail).map_err(|_| Failure::internal())?;
            Some((geometry, 0))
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
                let floor = nodes.first()?.spot;
                let tail = core::expiry_tail(&domain, 0).ok()?;
                let geometry = core::curve_geometry(
                    &nodes,
                    core::TailSlope::Known {
                        numerator: tail,
                        denominator: 1,
                    },
                )
                .ok()?;
                Some((geometry, floor))
            })
        }
        _ => None,
    };
    // The lowest sampled spot, where the sampled geometry begins.
    let floor = geometry.as_ref().map_or(0, |(_, floor)| *floor);
    let geometry = geometry.map(|(geometry, _)| geometry);
    let breakevens = geometry
        .as_ref()
        .map(|geometry| zeros(&geometry.breakevens));
    let mut curves = Vec::new();
    let mut range_percent = None;
    let mut payoff_table = None;
    let mut greeks = None;
    let mut chance_of_profit = None;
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
        range_percent = match span {
            Some(Span::Bounds(_)) => None,
            Some(Span::Percent(percent)) => spot.map(|_| percent),
            None => spot.map(|spot| fitted_percent(spot, &extras)),
        };
        let range = match span {
            Some(Span::Bounds(range)) => Some(range),
            _ => spot
                .zip(range_percent)
                .map(|(spot, percent)| api::SpotRange {
                    low: (spot as f64 * (1.0 - percent / 100.0)).round() as i64,
                    high: (spot as f64 * (1.0 + percent / 100.0)).round() as i64,
                }),
        };
        if let (Some(dates), Some(spot)) = (dates, spot) {
            for (leg, vol) in models.iter().zip(&volatilities) {
                if let Some(vol) = vol {
                    for at in [as_of, dates.projected_ms(), dates.later_ms(), front] {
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
        extras.extend(spot);
        let grid = range
            .and_then(|range| pricing::chart_grid(range.low, range.high, &extras))
            .unwrap_or_else(|| {
                let mut points: Vec<_> = domain.iter().map(|leg| leg.strike).chain([0]).collect();
                points.sort_unstable();
                points.dedup();
                points
            });
        if let Some(dates) = dates {
            let columns = values(&models, &volatilities, &grid, dates, rates, multiplier);
            for (kind, at) in [
                (api::CurveKind::Current, as_of),
                (api::CurveKind::Projected, dates.projected_ms()),
                (api::CurveKind::Later, dates.later_ms()),
                (api::CurveKind::FrontExpiry, front),
            ] {
                let nodes: Vec<_> = grid
                    .iter()
                    .enumerate()
                    .map(|(index, &spot)| {
                        let values = columns.iter().map(|leg| match kind {
                            api::CurveKind::Current => leg[index].current,
                            api::CurveKind::Projected => leg[index].projected,
                            api::CurveKind::Later => leg[index].later,
                            api::CurveKind::FrontExpiry => leg[index].front_expiry,
                        });
                        (spot, profit(&domain, terms, spot, values))
                    })
                    .collect();
                curves.push(api::PayoffCurve {
                    kind,
                    valuation_at: at,
                    estimated: models.iter().any(|leg| leg.settlement_ms > at),
                    breakevens: match kind {
                        api::CurveKind::FrontExpiry => breakevens.clone(),
                        _ => crossings(&nodes),
                    },
                    points: nodes
                        .into_iter()
                        .map(|(spot, pnl)| api::CurvePoint {
                            spot,
                            profit_loss_cents: pnl.map(core::cash_to_cents),
                        })
                        .collect(),
                });
            }
        } else if !mixed {
            curves.push(api::PayoffCurve {
                kind: api::CurveKind::FrontExpiry,
                valuation_at: front,
                estimated: false,
                breakevens: breakevens.clone(),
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
        // A requested percent or a fitted one. Explicit bounds give no table.
        payoff_table =
            table_size
                .zip(spot.zip(range_percent))
                .and_then(|(size, (spot, percent))| {
                    let dates = table::dates(as_of, front, size.columns)?;
                    let rows = table::spots(spot, percent, size.rows)
                        .into_iter()
                        .map(|spot| api::PayoffTableRow {
                            spot,
                            profit_loss_cents: dates
                                .iter()
                                .map(|&at| {
                                    profit(
                                        &domain,
                                        terms,
                                        spot,
                                        models.iter().zip(&volatilities).map(|(&leg, &iv)| {
                                            pricing::leg_value(leg, spot, at, rates, iv, multiplier)
                                        }),
                                    )
                                    .map(core::cash_to_cents)
                                })
                                .collect(),
                        })
                        .collect();
                    Some(api::PayoffTable { dates, rows })
                });
        greeks = spot
            .and_then(|spot| position_greeks(&legs, &volatilities, spot, as_of, rates, multiplier));
        chance_of_profit = geometry.as_ref().zip(spot).and_then(|(geometry, spot)| {
            let smile = strip
                .as_ref()
                .map(|strip| &strip.smile)
                .filter(|smile| smile.len() > 1)
                .map(|smile| smile.iter().map(|&(k, iv)| (k, iv * multiplier)).collect())
                .or_else(|| front_smile(&legs, &volatilities, front, multiplier))?;
            let bands: Vec<_> = geometry
                .profit_bands
                .iter()
                .map(|band| {
                    // Profit at the lowest sample holds on down to zero.
                    let from_floor = band.includes_low
                        && band.low.numerator == i128::from(floor) * band.low.denominator;
                    let low = if from_floor {
                        0.0
                    } else {
                        rational_points(band.low)
                    };
                    (low, band.high.map(rational_points))
                })
                .collect();
            let rates = strip.as_ref().map_or(rates, |strip| strip.forward);
            pricing::profit_probability(&bands, points(spot), front_years, rates, &smile)
        });
    }
    let limit_pricing = (!paid).then(|| {
        let effects = limit_effects(&ticket.api.legs);
        api::LimitPricing {
            cash_multiplier,
            direction_without_quotes: direction_without_quotes(ticket, &effects),
            effects,
        }
    });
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
        natural_debit_cents: live_market
            .and_then(|market| cash_at(&market.natural).ok().flatten())
            .map(core::cash_to_cents),
        market,
        limit_pricing,
        leg_marks: legs.iter().map(|leg| leg.market_price).collect(),
        limit_vs_mid: None,
        chance_of_profit,
        greeks,
        range_percent,
        table: payoff_table,
    })
}

/// Half as wide again as the farthest strike or breakeven from spot, from 1% to
/// 20%, rounded up to a tenth of a percent.
fn fitted_percent(spot: i64, points: &[i64]) -> f64 {
    let farthest = points
        .iter()
        .map(|&point| (point as f64 / spot as f64 - 1.0).abs())
        .fold(0.0, f64::max);
    let percent = (150.0 * farthest).clamp(1.0, 20.0);
    // The allowance keeps float error from adding a tenth.
    (percent * 10.0 - 1e-9).ceil() / 10.0
}

fn profit(
    legs: &[core::PayoffLeg],
    terms: Option<core::PayoffTerms>,
    spot: i64,
    values: impl Iterator<Item = Option<i64>>,
) -> Option<core::Cash> {
    let values: Vec<_> = values.collect::<Option<_>>()?;
    core::payoff_at(legs, terms?, spot, core::Values::Quantized(&values)).ok()
}

/// Where a sampled curve crosses zero, on straight lines between its samples.
fn crossings(nodes: &[(i64, Option<core::Cash>)]) -> Option<Vec<api::Breakeven>> {
    let nodes = nodes
        .iter()
        .map(|&(spot, pnl)| pnl.map(|pnl| core::CurvePoint { spot, pnl }))
        .collect::<Option<Vec<_>>>()?;
    let geometry = core::curve_geometry(&nodes, core::TailSlope::Indeterminate).ok()?;
    Some(zeros(&geometry.breakevens))
}

/// Sums the legs' model sensitivities now, in position dollars. None when a
/// live leg has no IV.
fn position_greeks(
    legs: &[Leg],
    volatilities: &[Option<pricing::Volatility>],
    spot: i64,
    as_of: i64,
    rates: pricing::Rates,
    multiplier: f64,
) -> Option<api::PositionGreeks> {
    let mut total = api::PositionGreeks {
        delta: 0.0,
        gamma: 0.0,
        theta: 0.0,
        vega: 0.0,
        rho: 0.0,
    };
    for (leg, &iv) in legs.iter().zip(volatilities) {
        // An expired leg needs no IV: only its intrinsic slope remains.
        let volatility = if leg.core.settlement_at > as_of {
            pricing::scaled_volatility(iv, multiplier)?
        } else {
            0.0
        };
        let unit = pricing::greeks(
            pricing::Valuation {
                side: leg.model.side,
                spot: points(spot),
                strike: points(leg.model.strike),
                years: pricing::years_to_expiry(as_of, leg.core.settlement_at),
                rates,
            },
            volatility,
        )?;
        let sign = match leg.core.side {
            core::PositionSide::Long => 1.0,
            core::PositionSide::Short => -1.0,
        };
        let size = sign * f64::from(leg.core.quantity) * f64::from(leg.core.multiplier);
        total.delta += size * unit.delta;
        total.gamma += size * unit.gamma;
        total.theta += size * unit.theta;
        total.vega += size * unit.vega;
        total.rho += size * unit.rho;
    }
    Some(total)
}

/// (strike, IV) for the legs expiring at the front. None when one has no IV.
fn front_smile(
    legs: &[Leg],
    volatilities: &[Option<pricing::Volatility>],
    front: i64,
    multiplier: f64,
) -> Option<Vec<(f64, f64)>> {
    legs.iter()
        .zip(volatilities)
        .filter(|(leg, _)| leg.core.settlement_at.abs_diff(front) <= pricing::HALF_DAY_MS)
        .map(|(leg, &iv)| {
            Some((
                points(leg.core.strike),
                pricing::scaled_volatility(iv, multiplier)?,
            ))
        })
        .collect()
}

fn rational_points(spot: core::RationalSpot) -> f64 {
    spot.numerator as f64 / spot.denominator as f64 / pricing::POINT_SCALE as f64
}

fn package_market(
    ticket: &api::OrderTicket,
    quotes: &BTreeMap<String, api::Quote>,
) -> Option<api::PackageMarket> {
    let mut natural = Vec::with_capacity(ticket.legs.len());
    let mut passive = Vec::with_capacity(ticket.legs.len());
    let mut stale = false;
    for leg in &ticket.legs {
        let quote = quotes.get(&leg.symbol)?;
        match quote.feed {
            api::FeedStatus::Offline => return None,
            api::FeedStatus::Stale => stale = true,
            api::FeedStatus::Live | api::FeedStatus::Delayed | api::FeedStatus::Unknown => {}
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
        stale,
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

/// How many expiry dates and roots the legs have.
fn expiries(ticket: &api::OrderTicket) -> usize {
    // An OSI symbol starts with its root and date.
    let distinct: BTreeSet<_> = ticket.legs.iter().map(|leg| leg.symbol.get(..12)).collect();
    distinct.len()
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

pub(crate) fn api_bound(cents: Option<api::MoneyCents>) -> api::PayoffBound {
    match cents {
        Some(cents) => api::PayoffBound::Finite { cents },
        None => api::PayoffBound::Unbounded,
    }
}

fn zeros(spans: &[core::ZeroSpan]) -> Vec<api::Breakeven> {
    let mut zeros: Vec<_> = spans.iter().filter_map(zero).collect();
    zeros.dedup();
    zeros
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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;

    const MINUTE: i64 = 60_000;
    const HOUR: i64 = 60 * MINUTE;

    #[test]
    fn a_double_calendar_can_pay_receive_or_trade_even_with_the_same_legs() {
        use api::PriceEffect::{Credit, Debit, Even};
        let legs = [
            ("SPXW  300118C05000000", api::Instruction::SellToOpen),
            ("SPXW  300118P04900000", api::Instruction::SellToOpen),
            ("SPXW  300125C05000000", api::Instruction::BuyToOpen),
            ("SPXW  300125P04900000", api::Instruction::BuyToOpen),
        ]
        .map(|(symbol, instruction)| api::OrderLeg {
            symbol: symbol.into(),
            instruction,
            quantity: 1,
        });
        let ticket = api::OrderTicket {
            symbol: "$SPX".into(),
            quantity: 3,
            limit: None,
            execution: None,
            stop_price: None,
            time_in_force: api::TimeInForce::Day,
            legs: legs.into(),
        };
        assert_eq!(limit_effects(&ticket.legs), [Debit, Credit, Even]);
        for (mids, effect, price) in [
            ([5, 7, 8, 6], Debit, 20_000),
            ([5, 7, 4, 6], Credit, 20_000),
            ([5, 7, 6, 6], Even, 0),
        ] {
            let quotes = ticket
                .legs
                .iter()
                .zip(mids)
                .map(|(leg, mid)| {
                    let quote = serde_json::from_value(serde_json::json!({
                        "symbol":leg.symbol,"feed":"live","bid":(mid-1)*10_000,"ask":(mid+1)*10_000
                    }))
                    .unwrap();
                    (leg.symbol.clone(), quote)
                })
                .collect();
            let market = package_market(&ticket, &quotes).unwrap();
            assert_eq!(market.mid, api::OrderLimit { effect, price });
            assert_eq!(market.natural.effect, Debit);
        }
    }

    #[test]
    fn equal_vertical_direction_is_known_without_quotes_for_calls_and_puts() {
        use api::Instruction::{BuyToOpen, SellToOpen};
        use api::PriceEffect::{Credit, Debit};
        for (buy, sell, effect) in [
            ("SPXW  300118C05000000", "SPXW  300118C05025000", Debit),
            ("SPXW  300118C05025000", "SPXW  300118C05000000", Credit),
            ("SPXW  300118P05025000", "SPXW  300118P05000000", Debit),
            ("SPXW  300118P05000000", "SPXW  300118P05025000", Credit),
        ] {
            let legs = vec![
                api::OrderLeg {
                    symbol: sell.into(),
                    instruction: SellToOpen,
                    quantity: 1,
                },
                api::OrderLeg {
                    symbol: buy.into(),
                    instruction: BuyToOpen,
                    quantity: 1,
                },
            ];
            let ticket = normalize(api::OrderTicket {
                symbol: "$SPX".into(),
                quantity: 1,
                limit: Some(classification_limit(&legs)),
                execution: None,
                stop_price: None,
                time_in_force: api::TimeInForce::Day,
                legs,
            })
            .unwrap();
            assert_eq!(
                direction_without_quotes(&ticket, &limit_effects(&ticket.api.legs)),
                Some(effect)
            );
        }
    }

    #[test]
    fn prices_from_a_closed_market_are_valued_when_they_were_quoted() {
        let (clock, front) = (1_000 * HOUR, 1_100 * HOUR);
        assert_eq!(priced_at(clock, front, None), clock);
        assert_eq!(priced_at(clock, front, Some(clock - MINUTE)), clock);
        assert_eq!(priced_at(clock, front, Some(clock + HOUR)), clock);
        let friday = clock - 60 * HOUR;
        assert_eq!(priced_at(clock, front, Some(friday)), friday);
        // Too old to stand for anything, and an expiry that has passed stays so.
        assert_eq!(priced_at(clock, front, Some(1)), clock);
        assert_eq!(priced_at(clock, clock - HOUR, Some(friday)), clock);
    }

    #[test]
    fn a_mark_from_another_spot_is_told_apart() {
        let close = 1_000 * HOUR;
        let evening = Some(close + 3 * HOUR);
        assert!(off_spot(Some(close), evening, true));
        assert!(off_spot(evening, Some(close), false));
        assert!(!off_spot(Some(close + HOUR), Some(close), false));
        assert!(off_spot(Some(close), Some(close + HOUR), true));
        assert!(!off_spot(None, evening, true));
    }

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
