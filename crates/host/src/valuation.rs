//! What a tracked position cost, returned and is worth, and its payoffs.

use std::{collections::BTreeMap, time::Duration};

use axum::{Json, extract::State};
use griddle_api as api;
use griddle_core as core;

use crate::{
    Body, Failure, Host, Result,
    analysis::{self, Cost, Ticket},
    market, now, orders, trades,
};

/// The net contracts and cash of some of a position's filled orders.
#[derive(Debug, Clone, PartialEq)]
struct Net {
    /// Never zero, in symbol order.
    contracts: Vec<api::NetContract>,
    /// Positive was paid. None when a fill price is missing.
    debit: Option<i64>,
}

fn multiplier(symbol: &str) -> Option<u32> {
    let (_, parsed) = market::osi(symbol).ok()?;
    Some(core::root_info(parsed.root).ok()?.default_multiplier)
}

/// The legs' shared multiplier. None when they differ.
fn common_multiplier(legs: &[api::OrderLeg]) -> Option<u32> {
    let first = multiplier(&legs.first()?.symbol)?;
    legs.iter()
        .all(|leg| multiplier(&leg.symbol) == Some(first))
        .then_some(first)
}

fn limit_cash(limit: &api::OrderLimit, units: u32, legs: &[api::OrderLeg]) -> Option<i64> {
    if limit.price == 0 {
        return Some(0);
    }
    let cash = core::position_cash(limit.price, i64::from(units), common_multiplier(legs)?).ok()?;
    match limit.effect {
        api::PriceEffect::Debit => Some(cash),
        api::PriceEffect::Credit => cash.checked_neg(),
        api::PriceEffect::Even => None,
    }
}

/// Cash of the order's fills in cents: positive was paid. `units` are its
/// confirmed packages. None without a fill or when a price is missing.
fn order_cash(order: &api::OrderSummary, units: u32) -> Option<i64> {
    if units == 0 {
        return None;
    }
    if order.fills.is_empty() {
        let effect = order
            .fill_effect
            .or(order.ticket.limit.as_ref().map(|limit| limit.effect))?;
        let price = order.average_fill_price?;
        return limit_cash(
            &api::OrderLimit { effect, price },
            units,
            &order.ticket.legs,
        );
    }
    let cash = order
        .fills
        .iter()
        .map(|fill| {
            let quantity = trades::signed(fill.instruction?, fill.quantity?);
            core::position_cash(fill.price?, quantity, multiplier(fill.symbol.as_deref()?)?).ok()
        })
        .collect::<Option<Vec<_>>>()?;
    core::cash_total(&cash)
}

fn leg_prices(order: &api::OrderSummary) -> Vec<api::LegPrice> {
    let single = order.ticket.legs.len() == 1;
    let price = |leg: &api::OrderLeg| {
        let fills = order
            .fills
            .iter()
            .filter(|fill| {
                fill.symbol.as_ref() == Some(&leg.symbol)
                    && fill.instruction == Some(leg.instruction)
            })
            .map(|fill| {
                Some(core::PriceFill {
                    price: fill.price?,
                    quantity: fill.quantity?,
                    side: core::PositionSide::Long,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let contracts = fills
            .iter()
            .try_fold(0u32, |sum, fill| sum.checked_add(fill.quantity))?;
        core::average_fill_price(&fills, contracts)
            .ok()
            .or(order.average_fill_price.filter(|_| single))
    };
    order
        .ticket
        .legs
        .iter()
        .enumerate()
        .map(|(index, leg)| {
            let filled = price(leg);
            api::LegPrice {
                price: filled.or_else(|| order.leg_marks.get(index).copied().flatten()),
                estimated: filled.is_none(),
            }
        })
        .collect()
}

/// An order with what its fills say. `closing_legs` need the whole position.
pub(crate) fn position_order(role: api::OrderRole, order: api::OrderSummary) -> api::PositionOrder {
    // An order that may have been sent may also have filled.
    let filled_units = orders::confirmed_packages(&order)
        .filter(|_| order.submission_state != api::SubmissionState::Unknown);
    api::PositionOrder {
        role,
        filled_units,
        net_debit_cents: filled_units.and_then(|units| order_cash(&order, units)),
        filled_at: order
            .fills
            .iter()
            .filter_map(|fill| fill.filled_at)
            .max()
            .or(order
                .entered_at
                .filter(|_| order.submission_state == api::SubmissionState::Paper)),
        leg_prices: leg_prices(&order),
        closing_legs: Vec::new(),
        order,
    }
}

/// Gives each order the closing legs for what is still held of its opening
/// legs. Together they close exactly the position's unexpired contracts that
/// those orders opened: a close counts against the oldest order first.
fn share_holdings(orders: &mut [api::PositionOrder], contracts: &[api::PositionContract]) {
    let mut held: BTreeMap<_, _> = contracts
        .iter()
        .filter_map(|contract| Some((contract.symbol.as_str(), contract.closing_leg.clone()?)))
        .collect();
    for entry in orders.iter_mut().rev() {
        let units = entry.filled_units.unwrap_or(0);
        for leg in &entry.order.ticket.legs {
            let Some(rest) = held.get_mut(leg.symbol.as_str()) else {
                continue;
            };
            let opened = match leg.instruction {
                api::Instruction::BuyToOpen => api::Instruction::SellToClose,
                api::Instruction::SellToOpen => api::Instruction::BuyToClose,
                _ => continue,
            };
            let quantity = leg.quantity.saturating_mul(units).min(rest.quantity);
            if opened == rest.instruction && quantity > 0 {
                rest.quantity -= quantity;
                entry.closing_legs.push(api::OrderLeg {
                    quantity,
                    ..rest.clone()
                });
            }
        }
    }
}

/// The legs of each order that closes the position: one order while they fit,
/// else one for each order that opened them. A close reserves its contract, so
/// each is closed whole in one order.
fn closing_orders(
    orders: &[api::PositionOrder],
    contracts: &[api::PositionContract],
) -> Vec<Vec<api::OrderLeg>> {
    const MOST_LEGS: usize = 4;
    let legs: Vec<_> = contracts
        .iter()
        .filter_map(|contract| contract.closing_leg.clone())
        .collect();
    let together = || legs.chunks(MOST_LEGS).map(<[_]>::to_vec).collect();
    if legs.len() <= MOST_LEGS {
        return together();
    }
    let mut rest = legs.clone();
    let mut closes: Vec<Vec<_>> = orders
        .iter()
        .map(|entry| {
            let of_order = |leg: &mut api::OrderLeg| {
                entry
                    .closing_legs
                    .iter()
                    .any(|closing| closing.symbol == leg.symbol)
            };
            rest.extract_if(.., of_order).collect()
        })
        .filter(|legs: &Vec<_>| !legs.is_empty())
        .collect();
    closes.extend(rest.chunks(MOST_LEGS).map(<[_]>::to_vec));
    if closes.len() > api::MAX_BATCH_ORDERS {
        return together();
    }
    closes
}

/// Nets the filled orders it `includes`. None when none has filled or one's
/// fills are unclear.
fn net(
    orders: &[api::PositionOrder],
    includes: impl Fn(&api::PositionOrder) -> bool,
) -> Option<Net> {
    let mut quantities = BTreeMap::<&str, i64>::new();
    let mut cash = Some(Vec::new());
    let mut filled = false;
    for entry in orders.iter().filter(|entry| includes(entry)) {
        let units = entry.filled_units?;
        if units == 0 {
            continue;
        }
        filled = true;
        for leg in &entry.order.ticket.legs {
            let quantity = trades::signed(leg.instruction, leg.quantity.checked_mul(units)?);
            let sum = quantities.entry(&leg.symbol).or_default();
            *sum = sum.checked_add(quantity)?;
        }
        cash = cash.zip(entry.net_debit_cents).map(|(mut cash, debit)| {
            cash.push(debit);
            cash
        });
    }
    filled.then(|| Net {
        contracts: contracts(quantities),
        debit: cash.and_then(|cash| core::cash_total(&cash)),
    })
}

fn contracts(quantities: BTreeMap<&str, i64>) -> Vec<api::NetContract> {
    quantities
        .into_iter()
        .filter(|(_, quantity)| *quantity != 0)
        .map(|(symbol, quantity)| api::NetContract {
            symbol: symbol.to_owned(),
            quantity,
        })
        .collect()
}

/// Whether an order built the position. One that only closes contracts did not,
/// even when it is recorded as an adjustment.
fn builds(entry: &api::PositionOrder) -> bool {
    entry.role != api::OrderRole::Closing
        && trades::infer_role(&entry.order.ticket) != api::OrderRole::Closing
}

fn first_fill(entry: &api::PositionOrder) -> Option<i64> {
    let fills = entry.order.fills.iter();
    fills
        .filter_map(|fill| fill.filled_at)
        .min()
        .or(entry.filled_at)
}

/// The profit and loss limits at a shared expiration. None for contracts that
/// expire at different times, which need a model.
fn expiry_bounds(net: &Net) -> Option<(api::PayoffBound, api::PayoffBound)> {
    let mut expiry = None;
    let legs = net
        .contracts
        .iter()
        .map(|contract| {
            let (_, parsed) = market::osi(&contract.symbol).ok()?;
            let info = core::root_info(parsed.root).ok()?;
            let key = (parsed.date, info.settlement);
            (*expiry.get_or_insert(key) == key).then_some(())?;
            Some(core::PayoffLeg {
                strike: parsed.strike,
                right: parsed.right,
                side: if contract.quantity > 0 {
                    core::PositionSide::Long
                } else {
                    core::PositionSide::Short
                },
                quantity: u32::try_from(contract.quantity.unsigned_abs()).ok()?,
                multiplier: info.default_multiplier,
                settlement_at: 0,
            })
        })
        .collect::<Option<Vec<_>>>()
        .filter(|legs| !legs.is_empty())?;
    let terms = core::PayoffTerms {
        stock_shares: 0,
        fees: 0,
        entry_debit: core::cash_from_cents(net.debit?).ok()?,
    };
    let curve = core::expiry_curve(&legs, terms).ok()?;
    let geometry = core::curve_geometry(&curve.nodes, curve.tail).ok()?;
    let bound = |bound| core::bound_to_cents(bound).ok().map(analysis::api_bound);
    Some((bound(geometry.max_profit)?, bound(geometry.max_loss)?))
}

fn percent(profit: i64, entry: Option<i64>) -> Option<f64> {
    let entry = entry?.unsigned_abs();
    (entry != 0).then(|| 100.0 * profit as f64 / entry as f64)
}

/// Completes a position read from storage: each order's closing legs, and the
/// summary without the marks, which [`mark`] adds.
pub(crate) fn summarize(position: &mut api::TrackedPosition, clock: i64) {
    let held = position.contracts.as_deref().unwrap_or_default();
    share_holdings(&mut position.orders, held);
    position.closing_orders = closing_orders(&position.orders, held);
    let orders = &position.orders;
    let entry = net(orders, builds);
    let exit = net(orders, |entry| !builds(entry));
    let package = entry
        .as_ref()
        .and_then(|net| analysis::holdings(&position.symbol, &net.contracts));
    let bounds = entry.as_ref().and_then(expiry_bounds);
    let entry_debit = entry.as_ref().and_then(|net| net.debit);
    let closed = position.state == api::PositionState::Closed;
    // Known once nothing is held, also while another order is working.
    let flat = position.contracts.as_ref().is_some_and(Vec::is_empty);
    let profit = net(orders, |_| true)
        .filter(|_| flat)
        .and_then(|net| net.debit?.checked_neg());
    let filled = || orders.iter().filter(|entry| entry.filled_units != Some(0));
    let opened_at = filled()
        .filter(|entry| builds(entry))
        .map(first_fill)
        .collect::<Option<Vec<_>>>()
        .and_then(|times| times.into_iter().min());
    let closed_at = filled()
        .filter(|_| closed)
        .map(|entry| entry.filled_at)
        .collect::<Option<Vec<_>>>()
        .and_then(|times| times.into_iter().max());
    let days_in_trade = opened_at
        .filter(|_| !closed || closed_at.is_some())
        .and_then(|opened| {
            let last = market::eastern_date(closed_at.unwrap_or(clock))?;
            u32::try_from((last - market::eastern_date(opened)?).num_days()).ok()
        });
    position.summary = api::PositionSummary {
        strategy_type: package.as_ref().map(|package| package.strategy),
        units: package.as_ref().map(units),
        entry_debit_cents: entry_debit,
        exit_credit_cents: exit.and_then(|net| net.debit?.checked_neg()),
        profit_loss_cents: profit,
        profit_loss_percent: profit.and_then(|profit| percent(profit, entry_debit)),
        max_profit: bounds.as_ref().map(|(profit, _)| *profit),
        max_loss: bounds.map(|(_, loss)| loss),
        opened_at,
        closed_at,
        days_in_trade,
        days_to_expiration: held
            .iter()
            .filter(|contract| !contract.expired)
            .filter_map(|contract| contract.contract.as_ref()?.expiration.days_to_expiration)
            .min(),
        ..Default::default()
    };
}

/// How many times the package's smallest whole ratio it holds.
fn units(package: &Ticket) -> u32 {
    let ratio = package.api.legs.iter().fold(0, |mut a, leg| {
        let mut b = leg.quantity;
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a
    });
    package.api.quantity.saturating_mul(ratio)
}

/// Adds the held contracts' value, sensitivities and open profit. A contract
/// without a mark, or one that has expired, leaves the total unknown.
fn mark(position: &mut api::TrackedPosition, quotes: &BTreeMap<String, api::Quote>) {
    let held = position.contracts.as_deref().unwrap_or_default();
    if held.is_empty() || held.iter().any(|contract| contract.expired) {
        return;
    }
    let Some(held) = held
        .iter()
        .map(|contract| {
            let quote = quotes.get(&contract.symbol)?;
            let multiplier = contract.contract.as_ref()?.multiplier?;
            Some((contract.quantity, multiplier, quote))
        })
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    let value = held
        .iter()
        .map(|(quantity, multiplier, quote)| {
            core::position_cash(analysis::leg_mark(quote)?, *quantity, *multiplier).ok()
        })
        .collect::<Option<Vec<_>>>()
        .and_then(|values| core::cash_total(&values));
    let profit = value
        .zip(net(&position.orders, |_| true).and_then(|net| net.debit))
        .and_then(|(value, debit)| core::cash_difference(value, debit));
    let total = |greek: fn(&api::Quote) -> Option<f64>| {
        held.iter()
            .map(|(quantity, multiplier, quote)| {
                Some(greek(quote)? * *quantity as f64 * f64::from(*multiplier))
            })
            .sum::<Option<f64>>()
    };
    let summary = &mut position.summary;
    summary.value_cents = value;
    summary.profit_loss_cents = profit;
    summary.profit_loss_percent =
        profit.and_then(|profit| percent(profit, summary.entry_debit_cents));
    summary.delta = total(|quote| quote.delta);
    summary.theta = total(|quote| quote.theta);
    if value.is_some() {
        summary.marked_at = held
            .iter()
            .map(|(_, _, quote)| quote.quote_at)
            .collect::<Option<Vec<_>>>()
            .and_then(|times| times.into_iter().min());
        summary.mark_feed =
            held.iter()
                .map(|(_, _, quote)| quote.feed)
                .max_by_key(|feed| match feed {
                    api::FeedStatus::Live => 0,
                    api::FeedStatus::Delayed => 1,
                    api::FeedStatus::Unknown => 2,
                    api::FeedStatus::Stale => 3,
                    api::FeedStatus::Offline => 4,
                });
    }
}

/// How long a list of positions waits for its marks.
const MARK_WAIT: Duration = Duration::from_secs(2);

/// Marks every position with one read of quotes. Without quotes in time the
/// marked amounts stay unknown; the read goes on, for the next list to find.
pub(crate) async fn mark_all(host: &Host, positions: &mut [api::TrackedPosition]) {
    let mut symbols: Vec<String> = positions
        .iter()
        .flat_map(|position| position.contracts.iter().flatten())
        .filter(|contract| !contract.expired && contract.contract.is_some())
        .map(|contract| contract.symbol.clone())
        .collect();
    symbols.sort_unstable();
    symbols.dedup();
    if symbols.is_empty() {
        return;
    }
    let session = host.session();
    let read = tokio::spawn(async move {
        let mut quotes = BTreeMap::new();
        for chunk in symbols.chunks(100) {
            if let Ok(read) = session.quote_data(chunk).await {
                quotes.extend(
                    read.quotes
                        .into_iter()
                        .map(|quote| (quote.symbol.clone(), quote)),
                );
            }
        }
        quotes
    });
    let Ok(Ok(quotes)) = tokio::time::timeout(MARK_WAIT, read).await else {
        return;
    };
    for position in positions {
        mark(position, &quotes);
    }
}

/// The payoffs a position offers, and the one to show first.
struct Views {
    current: Option<Net>,
    entry: Option<Net>,
    closing: Option<Net>,
    combined: Option<Net>,
    has_draft: bool,
    default: Option<api::PositionView>,
    closed_profit: Option<i64>,
}

impl Views {
    fn net(&self, view: api::PositionView) -> Option<&Net> {
        match view {
            api::PositionView::Current => self.current.as_ref(),
            api::PositionView::Entry => self.entry.as_ref(),
            api::PositionView::Closing => self.closing.as_ref(),
            api::PositionView::Combined => self.combined.as_ref(),
            api::PositionView::Order => None,
        }
    }

    fn list(&self) -> Vec<api::PositionView> {
        use api::PositionView::{Closing, Combined, Current, Entry, Order};
        [Current, Combined, Order, Entry, Closing]
            .into_iter()
            .filter(|view| self.net(*view).is_some() || (*view == Order && self.has_draft))
            .collect()
    }
}

/// Decides which payoffs to offer. An opening and its close would cancel to a
/// flat line, so the closing orders keep a payoff of their own, and a draft
/// that closes everything gives a result instead of a combined payoff.
fn views(position: &api::TrackedPosition, draft: Option<&Net>) -> Views {
    let orders = &position.orders;
    let with_contracts = |net: &Net| !net.contracts.is_empty();
    let entry = net(orders, builds).filter(with_contracts);
    let closing = net(orders, |entry| !builds(entry)).filter(with_contracts);
    let current = position
        .contracts
        .as_ref()
        .zip(net(orders, |_| true))
        .map(|(held, all)| Net {
            contracts: held
                .iter()
                .filter(|contract| !contract.expired && contract.contract.is_some())
                .map(|contract| api::NetContract {
                    symbol: contract.symbol.clone(),
                    quantity: contract.quantity,
                })
                .collect(),
            debit: all.debit,
        })
        .filter(with_contracts);
    let after = current.as_ref().zip(draft).and_then(|(current, draft)| {
        let mut quantities: BTreeMap<&str, i64> = current
            .contracts
            .iter()
            .map(|contract| (contract.symbol.as_str(), contract.quantity))
            .collect();
        for contract in &draft.contracts {
            let sum = quantities.entry(&contract.symbol).or_default();
            *sum = sum.checked_add(contract.quantity)?;
        }
        Some(Net {
            contracts: contracts(quantities),
            debit: current
                .debit
                .zip(draft.debit)
                .and_then(|(held, cost)| held.checked_add(cost)),
        })
    });
    let whole = position
        .contracts
        .iter()
        .flatten()
        .all(|contract| !contract.expired);
    let closed_profit = after
        .as_ref()
        .filter(|after| after.contracts.is_empty() && whole)
        .and_then(|after| after.debit?.checked_neg());
    let combined = after.filter(with_contracts);
    let default = if draft.is_some() {
        Some(if combined.is_some() {
            api::PositionView::Combined
        } else {
            api::PositionView::Order
        })
    } else if current.is_some() {
        Some(api::PositionView::Current)
    } else if entry.is_some() {
        Some(api::PositionView::Entry)
    } else {
        closing.as_ref().map(|_| api::PositionView::Closing)
    };
    Views {
        // Until something closes or expires, the entry is what is held.
        entry: entry.filter(|entry| Some(entry) != current.as_ref()),
        current,
        closing,
        combined,
        has_draft: draft.is_some(),
        default,
        closed_profit,
    }
}

/// The new orders under consideration, valued as one.
pub(crate) struct Drafts {
    net: Net,
    /// A single draft, which can have a named strategy and a market of its own,
    /// and whether it has a limit.
    single: Option<(Ticket, bool)>,
}

impl Drafts {
    /// None without a draft. Refuses drafts that cannot be one batch.
    pub(crate) async fn read(
        session: &crate::session::Session,
        symbol: &str,
        drafts: Vec<api::PositionDraft>,
    ) -> Result<Option<Self>> {
        if drafts.is_empty() {
            return Ok(None);
        }
        let mut tickets = Vec::with_capacity(drafts.len());
        for draft in drafts {
            let priced = draft.limit.is_some();
            let limit = draft
                .limit
                .unwrap_or_else(|| analysis::classification_limit(&draft.legs));
            let ticket = analysis::normalize(api::OrderTicket {
                symbol: symbol.to_owned(),
                quantity: draft.quantity,
                limit: Some(limit),
                execution: None,
                stop_price: None,
                time_in_force: api::TimeInForce::Day,
                legs: draft.legs,
            })?;
            tickets.push((ticket, priced));
        }
        crate::batches::check_together(tickets.iter().map(|(ticket, _)| &ticket.api))?;
        let mut cash = Some(Vec::new());
        for (ticket, priced) in &tickets {
            let limit = ticket.api.limit.as_ref().filter(|_| *priced);
            let cost = draft_cash(session, &ticket.api, limit).await;
            cash = cash.zip(cost).map(|(mut cash, cost)| {
                cash.push(cost);
                cash
            });
        }
        let net = Net {
            contracts: ordered(tickets.iter().map(|(ticket, _)| &ticket.api))
                .ok_or_else(|| Failure::invalid("Order quantity overflow"))?,
            debit: cash.and_then(|cash| core::cash_total(&cash)),
        };
        let single = (tickets.len() == 1).then(|| tickets.pop()).flatten();
        Ok(Some(Self { net, single }))
    }

    /// The payoff of the drafts on their own. Only a single draft has market
    /// and limit fields.
    pub(crate) async fn value(
        &self,
        session: &crate::session::Session,
        symbol: &str,
        mut options: analysis::Options,
    ) -> Result<api::AnalyzeResponse> {
        if let Some((ticket, priced)) = &self.single {
            options.cost = if *priced { Cost::Ticket } else { Cost::Marks };
            let mut value = analysis::evaluate(session, ticket, options).await?;
            if *priced {
                value.limit_vs_mid = analysis::limit_vs_mid(ticket, &value);
            }
            return Ok(value);
        }
        options.cost = paid(self.net.debit);
        let ticket = analysis::holdings(symbol, &self.net.contracts)
            .ok_or_else(|| Failure::invalid("Order quantity overflow"))?;
        analysis::evaluate(session, &ticket, options).await
    }
}

pub(crate) fn paid(cents: Option<i64>) -> Cost {
    Cost::Paid(cents.and_then(|cents| core::cash_from_cents(cents).ok()))
}

/// The net contracts the tickets trade. None when a count overflows.
pub(crate) fn ordered<'a>(
    tickets: impl Iterator<Item = &'a api::OrderTicket>,
) -> Option<Vec<api::NetContract>> {
    let mut quantities = BTreeMap::<&str, i64>::new();
    for ticket in tickets {
        for leg in &ticket.legs {
            let quantity =
                trades::signed(leg.instruction, leg.quantity.checked_mul(ticket.quantity)?);
            let sum = quantities.entry(&leg.symbol).or_default();
            *sum = sum.checked_add(quantity)?;
        }
    }
    Some(contracts(quantities))
}

/// Whether more calls are sold than bought, which loses without limit.
pub(crate) fn uncovered(contracts: &[api::NetContract]) -> bool {
    let calls: i128 = contracts
        .iter()
        .filter(|contract| {
            market::osi(&contract.symbol).is_ok_and(|(_, parsed)| parsed.right == core::Right::Call)
        })
        .map(|contract| i128::from(contract.quantity))
        .sum();
    calls < 0
}

/// The draft's cash at its limit, or else at its legs' marks.
async fn draft_cash(
    session: &crate::session::Session,
    ticket: &api::OrderTicket,
    limit: Option<&api::OrderLimit>,
) -> Option<i64> {
    if let Some(limit) = limit {
        return limit_cash(limit, ticket.quantity, &ticket.legs);
    }
    let symbols: Vec<_> = ticket.legs.iter().map(|leg| leg.symbol.clone()).collect();
    let quotes = session.quote_data(&symbols).await.ok()?.quotes;
    let cash = ticket
        .legs
        .iter()
        .map(|leg| {
            let quote = quotes.iter().find(|quote| quote.symbol == leg.symbol)?;
            let contracts = leg.quantity.checked_mul(ticket.quantity)?;
            core::position_cash(
                analysis::leg_mark(quote)?,
                trades::signed(leg.instruction, contracts),
                multiplier(&leg.symbol)?,
            )
            .ok()
        })
        .collect::<Option<Vec<_>>>()?;
    core::cash_total(&cash)
}

pub(crate) async fn analyze(
    State(host): State<Host>,
    Body(request): Body<api::AnalyzePositionRequest>,
) -> Result<Json<api::AnalyzePositionResponse>> {
    let mut options = analysis::scenario(
        request.iv_multiplier,
        request.date_percent,
        request.range_percent,
        request.table,
    )?;
    let position = host
        .0
        .db
        .read(|db| trades::position(db, &request.position_id))?;
    let session = host.session();
    let drafts = Drafts::read(&session, &position.symbol, request.drafts).await?;
    let views = views(&position, drafts.as_ref().map(|drafts| &drafts.net));
    let list = views.list();
    let view = request
        .view
        .filter(|view| list.contains(view))
        .or(views.default);
    let mut warnings = Vec::new();
    let mut contracts = Vec::new();
    let mut analysis = None;
    if let Some(view) = view {
        let net = match (view, &drafts) {
            (api::PositionView::Order, Some(drafts)) => Some(&drafts.net),
            _ => views.net(view),
        };
        if let Some(net) = net {
            contracts.clone_from(&net.contracts);
            if net.debit.is_none() {
                warnings
                    .push("A price is missing, so this payoff's profit and loss is unknown".into());
            }
        }
        if matches!(
            view,
            api::PositionView::Current | api::PositionView::Combined
        ) && position
            .contracts
            .iter()
            .flatten()
            .any(|contract| contract.expired)
        {
            warnings.push(
                "Expired contracts are left out, as their settlement value is not recorded".into(),
            );
        }
        analysis = match (view, &drafts) {
            (api::PositionView::Order, Some(drafts)) => {
                Some(drafts.value(&session, &position.symbol, options).await?)
            }
            _ => match net.and_then(|net| analysis::holdings(&position.symbol, &net.contracts)) {
                Some(ticket) => {
                    options.cost = paid(net.and_then(|net| net.debit));
                    Some(analysis::evaluate(&session, &ticket, options).await?)
                }
                None => None,
            },
        };
        if analysis.as_ref().is_some_and(|value| {
            value.estimated && value.front_expiry_at.is_some_and(|front| front <= now())
        }) {
            warnings.push(
                "The nearer expiration has passed, so this payoff can no longer be modeled".into(),
            );
        }
    }
    Ok(Json(api::AnalyzePositionResponse {
        view,
        views: list,
        contracts,
        analysis,
        closed_profit_loss_cents: views.closed_profit,
        warnings,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use api::{Instruction, OrderRole, PositionView, PriceEffect};
    use serde_json::json;

    const NEAR: &str = "SPXW  300118C05000000";
    const HIGH: &str = "SPXW  300118C05100000";
    const FAR: &str = "SPXW  300125C05000000";
    const CLOCK: i64 = 1_798_225_200_000;

    fn filled(
        role: OrderRole,
        legs: &[(&str, Instruction, u32)],
        units: u32,
        effect: PriceEffect,
        price: i64,
    ) -> api::PositionOrder {
        let legs: Vec<_> = legs
            .iter()
            .map(|(symbol, instruction, quantity)| {
                json!({"symbol": symbol, "instruction": instruction, "quantity": quantity})
            })
            .collect();
        position_order(
            role,
            serde_json::from_value(json!({
                "orderId": "ord_fixture", "submissionState": "paper", "status": "filled",
                "filledQuantity": units, "averageFillPrice": price, "enteredAt": CLOCK,
                "fills": [], "ticket": {
                    "symbol": "$SPX", "quantity": units, "timeInForce": "day", "legs": legs,
                    "limit": {"effect": effect, "price": price}
                }
            }))
            .unwrap(),
        )
    }

    fn position(orders: Vec<api::PositionOrder>) -> api::TrackedPosition {
        let clock = chrono::DateTime::from_timestamp_millis(CLOCK).unwrap();
        let (state, contracts) = trades::inventory(&orders, clock);
        let mut position = api::TrackedPosition {
            position_id: "pos_fixture".into(),
            strategy_id: None,
            name: "Fixture".into(),
            symbol: "$SPX".into(),
            mode: api::TradeMode::Paper,
            created_at: CLOCK,
            state,
            contracts,
            orders,
            closing_orders: Vec::new(),
            summary: Default::default(),
        };
        summarize(&mut position, CLOCK + 3 * 86_400_000);
        position
    }

    fn vertical(units: u32) -> api::PositionOrder {
        filled(
            OrderRole::Opening,
            &[
                (NEAR, Instruction::BuyToOpen, 1),
                (HIGH, Instruction::SellToOpen, 1),
            ],
            units,
            PriceEffect::Debit,
            240_000,
        )
    }

    fn close(units: u32, price: i64) -> api::PositionOrder {
        filled(
            OrderRole::Closing,
            &[
                (NEAR, Instruction::SellToClose, 1),
                (HIGH, Instruction::BuyToClose, 1),
            ],
            units,
            PriceEffect::Credit,
            price,
        )
    }

    fn quote(symbol: &str, mark: i64, feed: &str) -> (String, api::Quote) {
        let delta = if symbol == NEAR { 0.5 } else { 0.2 };
        let quote = json!({"symbol": symbol, "feed": feed, "mark": mark, "delta": delta,
            "theta": -delta, "quoteAt": CLOCK});
        (symbol.to_owned(), serde_json::from_value(quote).unwrap())
    }

    #[test]
    fn a_closed_position_realizes_its_exit_less_its_entry() {
        let position = position(vec![vertical(1), close(1, 222_500)]);
        assert_eq!(position.state, api::PositionState::Closed);
        let summary = &position.summary;
        assert_eq!(summary.entry_debit_cents, Some(240_000));
        assert_eq!(summary.exit_credit_cents, Some(222_500));
        assert_eq!(summary.profit_loss_cents, Some(-17_500));
        assert!((summary.profit_loss_percent.unwrap() + 7.291_666).abs() < 1e-5);
        assert_eq!(
            summary.max_loss,
            Some(api::PayoffBound::Finite { cents: 240_000 })
        );
        assert_eq!(summary.closed_at, Some(CLOCK));
        assert_eq!(summary.days_in_trade, Some(0));
        assert_eq!(summary.strategy_type, Some(api::StrategyType::Vertical));
        assert!(
            position
                .orders
                .iter()
                .all(|order| order.closing_legs.is_empty())
        );
        // The two orders would cancel to a flat line, so each keeps its own view.
        let views = views(&position, None);
        assert_eq!(views.list(), [PositionView::Entry, PositionView::Closing]);
        assert_eq!(views.default, Some(PositionView::Entry));
        assert_eq!(views.closing.unwrap().debit, Some(-222_500));
    }

    #[test]
    fn a_close_recorded_as_an_adjustment_stays_out_of_the_entry() {
        let mut exit = close(1, 222_500);
        exit.role = OrderRole::Adjustment;
        let position = position(vec![vertical(1), exit]);
        assert_eq!(position.summary.entry_debit_cents, Some(240_000));
        assert_eq!(position.summary.exit_credit_cents, Some(222_500));
        let views = views(&position, None);
        assert_eq!(views.list(), [PositionView::Entry, PositionView::Closing]);
    }

    #[test]
    fn an_order_that_may_have_been_sent_leaves_the_entry_unknown() {
        let mut order = vertical(1).order;
        order.submission_state = api::SubmissionState::Unknown;
        order.status = None;
        order.filled_quantity = None;
        let unknown = position_order(OrderRole::Adjustment, order);
        assert_eq!(unknown.filled_units, None);
        let position = position(vec![vertical(1), unknown]);
        assert_eq!(position.summary.entry_debit_cents, None);
        assert_eq!(position.summary.max_loss, None);
        assert_eq!(views(&position, None).list(), []);
    }

    #[test]
    fn a_flat_position_keeps_its_result_while_another_order_works() {
        let mut working = vertical(1).order;
        working.status = Some(api::OrderStatus::Working);
        working.filled_quantity = Some(0);
        let working = position_order(OrderRole::Opening, working);
        let position = position(vec![vertical(1), close(1, 222_500), working]);
        assert_eq!(position.state, api::PositionState::Pending);
        assert_eq!(position.summary.profit_loss_cents, Some(-17_500));
        assert_eq!(position.summary.closed_at, None);
    }

    #[test]
    fn a_position_opens_at_its_first_fill_and_closes_at_its_last() {
        const DAY: i64 = 86_400_000;
        let timed = |mut entry: api::PositionOrder, days: [i64; 2]| {
            let leg = &entry.order.ticket.legs[0];
            let fill = |day: i64| api::OrderFill {
                fill_id: None,
                symbol: Some(leg.symbol.clone()),
                instruction: Some(leg.instruction),
                quantity: Some(1),
                price: Some(240_000),
                filled_at: Some(CLOCK + day * DAY),
            };
            entry.order.fills = days.map(fill).into();
            position_order(entry.role, entry.order)
        };
        let single =
            |role, instruction, effect| filled(role, &[(NEAR, instruction, 1)], 2, effect, 240_000);
        let open = single(
            OrderRole::Opening,
            Instruction::BuyToOpen,
            PriceEffect::Debit,
        );
        let exit = single(
            OrderRole::Closing,
            Instruction::SellToClose,
            PriceEffect::Credit,
        );
        // Part of it closed before the rest had opened.
        let position = position(vec![timed(open, [0, 2]), timed(exit, [1, 5])]);
        assert_eq!(position.summary.opened_at, Some(CLOCK));
        assert_eq!(position.summary.closed_at, Some(CLOCK + 5 * DAY));
        assert_eq!(position.summary.days_in_trade, Some(5));
    }

    #[test]
    fn open_profit_counts_partial_closes_and_the_held_value() {
        let mut position = position(vec![vertical(3), close(1, 300_000)]);
        assert_eq!(position.summary.units, Some(3));
        assert_eq!(position.summary.profit_loss_cents, None);
        assert_eq!(position.summary.days_in_trade, Some(3));
        let quotes = [quote(NEAR, 400_000, "live"), quote(HIGH, 150_000, "stale")].into();
        mark(&mut position, &quotes);
        let summary = &position.summary;
        // Paid 7,200, took 3,000 back, and two spreads at 25.00 remain.
        assert_eq!(summary.value_cents, Some(500_000));
        assert_eq!(summary.profit_loss_cents, Some(80_000));
        assert_eq!(summary.mark_feed, Some(api::FeedStatus::Stale));
        // Two spreads of 100 shares at 0.50 less 0.20.
        assert!((summary.delta.unwrap() - 60.0).abs() < 1e-9);
        assert!((summary.theta.unwrap() + 60.0).abs() < 1e-9);

        let mut unmarked = position.clone();
        unmarked.summary = Default::default();
        mark(&mut unmarked, &[quote(NEAR, 400_000, "live")].into());
        assert_eq!(unmarked.summary.value_cents, None);
        assert_eq!(unmarked.summary.profit_loss_cents, None);
    }

    #[test]
    fn closing_legs_cover_the_holdings_once_with_the_oldest_order_closed_first() {
        let position = position(vec![vertical(1), vertical(2), close(2, 250_000)]);
        let legs: Vec<Vec<_>> = position
            .orders
            .iter()
            .map(|order| {
                order
                    .closing_legs
                    .iter()
                    .map(|leg| (leg.symbol.as_str(), leg.instruction, leg.quantity))
                    .collect()
            })
            .collect();
        assert_eq!(
            legs,
            [
                vec![],
                vec![
                    (NEAR, Instruction::SellToClose, 1),
                    (HIGH, Instruction::BuyToClose, 1)
                ],
                vec![],
            ]
        );
    }

    #[test]
    fn a_position_closes_in_one_order_or_in_one_for_each_that_opened_it() {
        let opening = |legs: &[(&str, Instruction, u32)]| {
            filled(OrderRole::Opening, legs, 1, PriceEffect::Debit, 10_000)
        };
        let closes = |orders| -> Vec<Vec<_>> {
            let position = position(orders);
            let legs = |order: &Vec<api::OrderLeg>| {
                let leg = |leg: &api::OrderLeg| (leg.symbol.clone(), leg.instruction, leg.quantity);
                order.iter().map(leg).collect()
            };
            position.closing_orders.iter().map(legs).collect()
        };
        let sell = |symbol: &str| (symbol.to_owned(), Instruction::SellToClose, 1);
        let short = |quantity| (HIGH.to_owned(), Instruction::BuyToClose, quantity);
        assert_eq!(closes(vec![]), Vec::<Vec<_>>::new());
        assert_eq!(
            closes(vec![
                vertical(1),
                opening(&[(FAR, Instruction::BuyToOpen, 1)])
            ]),
            [[sell(NEAR), short(1), sell(FAR)]]
        );
        const PUTS: [&str; 3] = [
            "SPXW  300118P04700000",
            "SPXW  300118P04800000",
            "SPXW  300118P04900000",
        ];
        let [low, middle, high] = PUTS.map(|put| (put, Instruction::BuyToOpen, 1));
        // Both opened the short call. It is closed once, and whole.
        assert_eq!(
            closes(vec![
                vertical(1),
                opening(&[(HIGH, Instruction::SellToOpen, 1), low, middle, high]),
            ]),
            [
                vec![sell(NEAR), short(2)],
                PUTS.map(sell).into_iter().collect()
            ]
        );
        // More orders than a batch takes are packed.
        let strikes: Vec<_> = (1..=9)
            .map(|n| format!("SPXW  300118P0{n}000000"))
            .collect();
        let singles = strikes
            .iter()
            .map(|put| opening(&[(put, Instruction::BuyToOpen, 1)]));
        let sizes: Vec<_> = closes(singles.collect()).iter().map(Vec::len).collect();
        assert_eq!(sizes, [4, 4, 1]);
    }

    #[test]
    fn a_draft_is_combined_when_it_opens_and_stands_alone_when_it_closes() {
        let position = position(vec![vertical(1)]);
        let draft = |legs: &[(&str, Instruction, u32)], debit| {
            let ticket = filled(OrderRole::Opening, legs, 1, PriceEffect::Debit, 10_000)
                .order
                .ticket;
            Net {
                contracts: ordered([&ticket].into_iter()).unwrap(),
                debit,
            }
        };
        let roll = draft(
            &[
                (NEAR, Instruction::SellToClose, 1),
                (FAR, Instruction::BuyToOpen, 1),
            ],
            Some(50_000),
        );
        let rolled = views(&position, Some(&roll));
        assert_eq!(rolled.default, Some(PositionView::Combined));
        assert_eq!(
            rolled.list(),
            [
                PositionView::Current,
                PositionView::Combined,
                PositionView::Order
            ]
        );
        let net = rolled.combined.unwrap();
        assert_eq!(net.debit, Some(290_000));
        let held: Vec<_> = net
            .contracts
            .iter()
            .map(|contract| (contract.symbol.as_str(), contract.quantity))
            .collect();
        assert_eq!(held, [(HIGH, -1), (FAR, 1)]);

        // What a partial close leaves matters more than the close by itself.
        let part = draft(&[(HIGH, Instruction::BuyToClose, 1)], Some(100_000));
        let partly = views(&position, Some(&part));
        assert_eq!(partly.default, Some(PositionView::Combined));

        let exit = |debit| {
            draft(
                &[
                    (NEAR, Instruction::SellToClose, 1),
                    (HIGH, Instruction::BuyToClose, 1),
                ],
                debit,
            )
        };
        let closed = views(&position, Some(&exit(Some(-222_500))));
        assert_eq!(closed.default, Some(PositionView::Order));
        assert_eq!(closed.list(), [PositionView::Current, PositionView::Order]);
        assert_eq!(closed.closed_profit, Some(-17_500));
        let unpriced = views(&position, Some(&exit(None)));
        assert_eq!(unpriced.closed_profit, None);
    }

    #[test]
    fn executions_give_the_cash_and_leg_prices_and_a_missing_price_gives_neither() {
        let mut order = vertical(2).order;
        order.average_fill_price = Some(1);
        order.leg_marks = vec![Some(410_000), Some(160_000)];
        let fill = |symbol: &str, instruction, quantity, price| api::OrderFill {
            fill_id: None,
            symbol: Some(symbol.into()),
            instruction: Some(instruction),
            quantity: Some(quantity),
            price,
            filled_at: Some(CLOCK + i64::from(quantity)),
        };
        order.fills = vec![
            fill(NEAR, Instruction::BuyToOpen, 1, Some(400_000)),
            fill(NEAR, Instruction::BuyToOpen, 1, Some(410_000)),
            fill(HIGH, Instruction::SellToOpen, 2, Some(160_000)),
        ];
        let entry = position_order(OrderRole::Opening, order.clone());
        assert_eq!(entry.net_debit_cents, Some(490_000));
        assert_eq!(entry.filled_at, Some(CLOCK + 2));
        assert_eq!(entry.leg_prices[0].price, Some(405_000));
        assert!(!entry.leg_prices[0].estimated);

        order.fills[2].price = None;
        let entry = position_order(OrderRole::Opening, order);
        assert_eq!(entry.net_debit_cents, None);
        assert_eq!(entry.leg_prices[1].price, Some(160_000));
        assert!(entry.leg_prices[1].estimated);
    }

    #[test]
    fn a_paper_market_credit_is_received_and_more_than_four_legs_still_net() {
        let mut order = vertical(1).order;
        order.ticket.limit = None;
        order.ticket.execution = Some(api::OrderExecution::Market);
        assert_eq!(order_cash(&order, 1), None);
        order.fill_effect = Some(PriceEffect::Credit);
        assert_eq!(order_cash(&order, 1), Some(-240_000));

        let wide = filled(
            OrderRole::Adjustment,
            &[
                ("SPXW  300118P04900000", Instruction::SellToOpen, 2),
                ("SPXW  300118P04800000", Instruction::BuyToOpen, 2),
                ("SPXW  300118P04700000", Instruction::BuyToOpen, 2),
            ],
            1,
            PriceEffect::Credit,
            100_000,
        );
        let position = position(vec![vertical(2), wide]);
        assert_eq!(position.summary.units, Some(2));
        assert_eq!(
            position.summary.strategy_type,
            Some(api::StrategyType::Custom)
        );
        assert_eq!(position.summary.entry_debit_cents, Some(380_000));
        assert!(position.summary.max_loss.is_some());
    }
}
