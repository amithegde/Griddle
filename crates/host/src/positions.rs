use std::collections::{BTreeMap, BTreeSet};

use axum::{Json, extract::State, http::StatusCode};
use griddle_api as api;
use griddle_core as core;
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use crate::{Body, Failure, Host, Result, analysis, market, session::Session};

pub(crate) async fn positions(State(host): State<Host>) -> Result<Json<api::PositionsResponse>> {
    let session = host.session();
    let account = host.default_account(&session).await?;
    Ok(Json(api::PositionsResponse {
        positions: fetch_positions(&host, &session, &account).await?,
    }))
}

async fn fetch_positions(
    host: &Host,
    session: &Session,
    account: &str,
) -> Result<Vec<api::Position>> {
    let rows = {
        let mut cache = session.positions_cache.lock().await;
        if let Some((read, (owner, rows))) = &*cache
            && owner == account
            && read.elapsed() < std::time::Duration::from_secs(15)
        {
            rows.clone()
        } else {
            let rows = session.broker.positions(account).await?;
            *cache = Some((
                tokio::time::Instant::now(),
                (account.to_owned(), rows.clone()),
            ));
            rows
        }
    };
    let mut records = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in rows {
        let Some(symbol) = raw.instrument.symbol.as_deref() else {
            continue;
        };
        if raw
            .instrument
            .asset_type
            .as_deref()
            .is_some_and(|kind| kind != "OPTION")
        {
            continue;
        }
        let Ok(contract) = market::contract(symbol, None, None) else {
            continue;
        };
        if !seen.insert(contract.symbol.clone()) {
            continue;
        }
        let quantity = match (raw.long_quantity, raw.short_quantity) {
            (None, None) => continue,
            (long, short) => match (
                market::whole_u32(long.unwrap_or(0.0)),
                market::whole_u32(short.unwrap_or(0.0)),
            ) {
                (Some(long), Some(short)) => core::net_position_quantity(long, short),
                _ => continue,
            },
        };
        if quantity == 0 {
            continue;
        }
        let Some(underlying) = raw
            .instrument
            .underlying_symbol
            .as_deref()
            .and_then(|symbol| market::underlying(symbol).ok())
            .or_else(|| {
                market::osi(&contract.symbol)
                    .ok()
                    .map(|(_, parsed)| market::root_underlying(&market::root(parsed)))
            })
        else {
            continue;
        };
        let average = raw.average_price.and_then(market::price);
        let value = raw.market_value.filter(|number| number.is_finite());
        records.push((contract, underlying, quantity, average, value));
    }
    let symbols: Vec<_> = records
        .iter()
        .map(|(contract, _, _, _, _)| contract.symbol.clone())
        .collect();
    let mut quotes = BTreeMap::new();
    for chunk in symbols.chunks(100) {
        if let Ok(result) = session.quote_data(chunk).await {
            quotes.extend(
                result
                    .quotes
                    .into_iter()
                    .map(|quote| (quote.symbol.clone(), quote)),
            );
        }
    }
    host.0.db.write(|tx| {
        records.into_iter().map(|(contract, underlying_symbol, quantity, average_price, value)| {
            let generated = Uuid::new_v4().to_string();
            tx.execute(
                "INSERT INTO position_keys(account,symbol,id) VALUES(?1,?2,?3) ON CONFLICT(account,symbol) DO NOTHING",
                params![account, contract.symbol, generated],
            )?;
            let id = tx.query_row("SELECT id FROM position_keys WHERE account=?1 AND symbol=?2", params![account, contract.symbol], |row| row.get(0))?;
            let quote = quotes.get(&contract.symbol);
            // A stale quote says less than Schwab's own valuation.
            let current_quote = quote.filter(|quote| quote.feed != api::FeedStatus::Stale);
            let mark = current_quote.and_then(|quote| quote.mark.or(quote.last)).or_else(|| {
                market::price(value? / (quantity as f64 * f64::from(contract.multiplier?)))
            });
            let cost = average_price.zip(contract.multiplier)
                .and_then(|(price, multiplier)| core::position_cash(price, quantity, multiplier).ok());
            let current = mark.zip(contract.multiplier)
                .and_then(|(price, multiplier)| core::position_cash(price, quantity, multiplier).ok());
            let profit = current.zip(cost).and_then(|(value, cost)| core::cash_difference(value, cost));
            let opening_leg = trade_leg(&contract.symbol, quantity, true);
            let closing_leg = trade_leg(&contract.symbol, quantity, false);
            Ok(api::Position {
                opening_leg, closing_leg,
                position_id: id, underlying_symbol, contract, quantity, average_price, mark,
                profit_loss_cents: profit,
                profit_loss_percent: percent(profit, cost),
                delta: quote.and_then(|quote| quote.delta),
                theta: quote.and_then(|quote| quote.theta),
            })
        }).collect()
    })
}

/// None when the holding is too large for a ticket leg.
fn trade_leg(symbol: &str, holding: i64, opening: bool) -> Option<api::OrderLeg> {
    use api::Instruction::*;
    Some(api::OrderLeg {
        symbol: symbol.to_owned(),
        quantity: holding.unsigned_abs().try_into().ok()?,
        instruction: match (opening, holding > 0) {
            (true, true) => BuyToOpen,
            (true, false) => SellToOpen,
            (false, true) => SellToClose,
            (false, false) => BuyToClose,
        },
    })
}

fn percent(profit: Option<i64>, cost: Option<i64>) -> Option<f64> {
    let cost = cost?.unsigned_abs();
    let profit = profit?;
    (cost != 0).then_some(100.0 * profit as f64 / cost as f64)
}

struct Group {
    id: String,
    name: String,
    account: String,
    symbol: String,
    members: Vec<String>,
}

fn group(db: &Connection, id: &str) -> Result<Group> {
    let (name, account, symbol) = db
        .query_row(
            "SELECT name,account,symbol FROM strategy_groups WHERE id=?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?
        .ok_or_else(|| Failure::missing("Strategy group not found"))?;
    let mut query =
        db.prepare("SELECT position_id FROM strategy_members WHERE group_id=?1 ORDER BY sequence")?;
    let members = query
        .query_map([id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Group {
        id: id.to_string(),
        name,
        account,
        symbol,
        members,
    })
}

fn materialize(group: Group, positions: &[api::Position]) -> api::StrategyGroup {
    let legs: Vec<_> = group
        .members
        .iter()
        .filter_map(|id| {
            positions
                .iter()
                .find(|position| &position.position_id == id)
                .cloned()
        })
        .collect();
    let complete = legs.len() == group.members.len() && !legs.is_empty();
    let total = |price: fn(&api::Position) -> Option<api::Price>| {
        if !complete {
            return None;
        }
        let values = legs
            .iter()
            .map(|leg| {
                core::position_cash(price(leg)?, leg.quantity, leg.contract.multiplier?).ok()
            })
            .collect::<Option<Vec<_>>>()?;
        core::cash_total(&values)
    };
    let net_cost_cents = total(|leg| leg.average_price);
    let value_cents = total(|leg| leg.mark);
    let profit_loss_cents = value_cents
        .zip(net_cost_cents)
        .and_then(|(value, cost)| core::cash_difference(value, cost));
    let orders = legs
        .iter()
        .map(|leg| leg.opening_leg.clone())
        .collect::<Option<Vec<_>>>();
    let strategy_type = complete.then_some(orders).flatten().and_then(|orders| {
        analysis::normalize(api::OrderTicket {
            symbol: group.symbol.clone(),
            quantity: 1,
            time_in_force: api::TimeInForce::Day,
            execution: None,
            stop_price: None,
            limit: Some(analysis::classification_limit(&orders)),
            legs: orders,
        })
        .ok()
        .map(|ticket| ticket.strategy)
    });
    let days_to_expiration = if complete {
        legs.iter()
            .map(|leg| leg.contract.expiration.days_to_expiration)
            .collect::<Option<Vec<_>>>()
            .and_then(|days| days.into_iter().min())
    } else {
        None
    };
    api::StrategyGroup {
        group_id: group.id,
        name: group.name,
        symbol: group.symbol,
        strategy_type,
        legs,
        opened_at: None,
        days_to_expiration,
        net_cost_cents,
        value_cents,
        profit_loss_cents,
        profit_loss_percent: percent(profit_loss_cents, net_cost_cents),
    }
}

pub(crate) async fn groups(State(host): State<Host>) -> Result<Json<api::StrategyGroupsResponse>> {
    let saved = host.0.db.read(|db| {
        let mut query = db.prepare("SELECT id FROM strategy_groups ORDER BY name,id")?;
        query
            .query_map([], |row| row.get::<_, String>(0))?
            .map(|id| group(db, &id?))
            .collect::<Result<Vec<_>>>()
    })?;
    if saved.is_empty() {
        return Ok(Json(api::StrategyGroupsResponse { groups: Vec::new() }));
    }
    let session = host.session();
    let linked = session.accounts(false).await.unwrap_or_default();
    let mut live = BTreeMap::new();
    for group in &saved {
        if !live.contains_key(&group.account)
            && linked
                .iter()
                .any(|account| account.hash_value == group.account)
        {
            let positions = fetch_positions(&host, &session, &group.account)
                .await
                .unwrap_or_default();
            live.insert(group.account.clone(), positions);
        }
    }
    let groups = saved
        .into_iter()
        .map(|group| {
            let positions = live.get(&group.account).map_or(&[][..], Vec::as_slice);
            materialize(group, positions)
        })
        .collect();
    Ok(Json(api::StrategyGroupsResponse { groups }))
}

pub(crate) async fn create(
    State(host): State<Host>,
    Body(request): Body<api::CreateStrategyGroupRequest>,
) -> Result<Json<api::StrategyGroupResponse>> {
    let name = name(&request.name)?;
    let members = request.position_ids;
    let distinct: BTreeSet<_> = members.iter().collect();
    if members.is_empty() || members.len() > 4 || distinct.len() != members.len() {
        return Err(Failure::invalid("Select one to four distinct positions"));
    }
    let session = host.session();
    let account = host.default_account(&session).await?;
    let positions = fetch_positions(&host, &session, &account).await?;
    let chosen: Vec<_> = members
        .iter()
        .map(|id| {
            positions
                .iter()
                .find(|position| &position.position_id == id)
                .ok_or_else(|| Failure::missing("Position not found"))
        })
        .collect::<Result<_>>()?;
    let symbol = chosen[0].underlying_symbol.clone();
    if chosen.iter().any(|leg| leg.underlying_symbol != symbol) {
        return Err(Failure::invalid(
            "Grouped positions must share an underlying",
        ));
    }
    let id = Uuid::new_v4().to_string();
    let group = host.0.db.write(|tx| {
        tx.execute(
            "INSERT INTO strategy_groups(id,name,account,symbol) VALUES(?1,?2,?3,?4)",
            params![id, name, account, symbol],
        )?;
        for (sequence, member) in members.iter().enumerate() {
            if tx.execute(
                "INSERT INTO strategy_members(group_id,position_id,sequence) VALUES(?1,?2,?3)
                ON CONFLICT(position_id) DO NOTHING",
                params![id, member, sequence],
            )? == 0
            {
                return Err(Failure::conflict(
                    "Position already belongs to a strategy group",
                ));
            }
        }
        group(tx, &id)
    })?;
    Ok(Json(api::StrategyGroupResponse {
        group: materialize(group, &positions),
    }))
}

pub(crate) async fn rename(
    State(host): State<Host>,
    Body(request): Body<api::RenameStrategyGroupRequest>,
) -> Result<Json<api::StrategyGroupResponse>> {
    let name = name(&request.name)?;
    let group = host.0.db.write(|tx| {
        tx.execute(
            "UPDATE strategy_groups SET name=?2 WHERE id=?1",
            params![request.group_id, name],
        )?;
        group(tx, &request.group_id)
    })?;
    let positions = fetch_positions(&host, &host.session(), &group.account)
        .await
        .unwrap_or_default();
    Ok(Json(api::StrategyGroupResponse {
        group: materialize(group, &positions),
    }))
}

pub(crate) async fn ungroup(
    State(host): State<Host>,
    Body(request): Body<api::UngroupStrategyRequest>,
) -> Result<StatusCode> {
    host.0.db.write(|tx| {
        if tx.execute(
            "DELETE FROM strategy_groups WHERE id=?1",
            [&request.group_id],
        )? == 0
        {
            return Err(Failure::missing("Strategy group not found"));
        }
        Ok(StatusCode::NO_CONTENT)
    })
}

fn name(value: &str) -> Result<&str> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 100 || value.chars().any(char::is_control) {
        return Err(Failure::invalid("Invalid strategy group name"));
    }
    Ok(value)
}
