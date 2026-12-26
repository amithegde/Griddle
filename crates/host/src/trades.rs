use std::collections::BTreeMap;

use axum::{Json, extract::State};
use chrono::{DateTime, Utc};
use chrono_tz::America::New_York;
use griddle_api as api;
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use crate::{Body, Failure, Host, Result, market, now, orders, valuation};

pub(crate) fn id(prefix: &str) -> String {
    format!("{prefix}_{}", Uuid::new_v4())
}

pub(crate) fn name(value: &str) -> Result<&str> {
    let value = value.trim();
    if value.is_empty() || value.len() > 120 || value.chars().any(char::is_control) {
        return Err(Failure::invalid(
            "Enter a name of 1 to 120 bytes without control characters",
        ));
    }
    Ok(value)
}

fn mode(value: api::TradeMode) -> &'static str {
    match value {
        api::TradeMode::Paper => "paper",
        api::TradeMode::Live => "live",
    }
}

fn role(value: api::OrderRole) -> &'static str {
    match value {
        api::OrderRole::Opening => "opening",
        api::OrderRole::Adjustment => "adjustment",
        api::OrderRole::Closing => "closing",
    }
}

fn read_role(value: &str) -> Result<api::OrderRole> {
    match value {
        "opening" => Ok(api::OrderRole::Opening),
        "adjustment" => Ok(api::OrderRole::Adjustment),
        "closing" => Ok(api::OrderRole::Closing),
        _ => Err(Failure::internal()),
    }
}

const STRATEGY_COLUMNS: &str = "SELECT s.id,s.name,a.account
    FROM strategies s LEFT JOIN strategy_accounts a ON s.id=a.strategy_id";

fn strategy_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<api::Strategy> {
    Ok(api::Strategy {
        strategy_id: row.get(0)?,
        name: row.get(1)?,
        account_id: row.get(2)?,
    })
}

fn read_strategy(db: &Connection, id: &str) -> Result<api::Strategy> {
    db.query_row(
        &format!("{STRATEGY_COLUMNS} WHERE s.id=?1"),
        [id],
        strategy_row,
    )
    .optional()?
    .ok_or_else(|| Failure::missing("Strategy not found"))
}

pub(crate) fn strategy_account(db: &Connection, id: Option<&str>) -> Result<Option<String>> {
    match id {
        Some(id) => Ok(read_strategy(db, id)?.account_id),
        None => Ok(None),
    }
}

pub(crate) async fn strategies(State(host): State<Host>) -> Result<Json<Vec<api::Strategy>>> {
    host.0.db.read(|db| {
        let mut query = db.prepare(&format!("{STRATEGY_COLUMNS} ORDER BY s.name,s.id"))?;
        let strategies = query
            .query_map([], strategy_row)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Json(strategies))
    })
}

pub(crate) async fn save_strategy(
    State(host): State<Host>,
    Body(input): Body<api::SaveStrategyRequest>,
) -> Result<Json<api::Strategy>> {
    let name = name(&input.name)?;
    host.0.db.write(|tx| {
        let strategy_id = input.strategy_id.clone().unwrap_or_else(|| id("strat"));
        let duplicate: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM strategies WHERE name=?1 AND id<>?2)",
            params![name, strategy_id],
            |row| row.get(0),
        )?;
        if duplicate {
            return Err(Failure::conflict("A strategy already has that name"));
        }
        if input.strategy_id.is_some() {
            if tx.execute(
                "UPDATE strategies SET name=?2 WHERE id=?1",
                params![strategy_id, name],
            )? == 0
            {
                return Err(Failure::missing("Strategy not found"));
            }
        } else {
            tx.execute(
                "INSERT INTO strategies(id,name) VALUES(?1,?2)",
                params![strategy_id, name],
            )?;
        }
        read_strategy(tx, &strategy_id).map(Json)
    })
}

/// Changes routing for new Live trades only. A null account restores the default.
/// Saving an override requires a current Schwab session that links that account.
pub(crate) async fn save_strategy_account(
    State(host): State<Host>,
    Body(input): Body<api::SaveStrategyAccountRequest>,
) -> Result<Json<api::Strategy>> {
    let session = host.session();
    let account = match input.account {
        api::StrategyAccountSelection::Default => None,
        api::StrategyAccountSelection::Linked { account_id } => Some(account_id),
    };
    if let Some(account) = &account {
        crate::accounts::linked_for_setting(&session, account).await?;
    }
    let _sign_ins = host.sign_ins();
    if account.is_some() && host.session().id != session.id {
        return Err(Failure::conflict(
            "The Schwab connection changed. Reload the accounts.",
        ));
    }
    host.0.db.write(|tx| {
        check_strategy(tx, Some(&input.strategy_id))?;
        if let Some(account) = account {
            tx.execute(
                "INSERT INTO strategy_accounts(strategy_id,account) VALUES(?1,?2)
                 ON CONFLICT(strategy_id) DO UPDATE SET account=excluded.account",
                params![input.strategy_id, account],
            )?;
        } else {
            tx.execute(
                "DELETE FROM strategy_accounts WHERE strategy_id=?1",
                [&input.strategy_id],
            )?;
        }
        read_strategy(tx, &input.strategy_id).map(Json)
    })
}

fn check_strategy(db: &Connection, strategy: Option<&str>) -> Result<()> {
    if let Some(strategy) = strategy {
        let exists: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM strategies WHERE id=?1)",
            [strategy],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(Failure::missing("Strategy not found"));
        }
    }
    Ok(())
}

fn add_position(
    db: &Connection,
    input: &api::CreateTrackedPositionRequest,
    account: Option<&str>,
    at: i64,
) -> Result<String> {
    check_strategy(db, input.strategy_id.as_deref())?;
    let position_id = id("pos");
    db.execute(
        "INSERT INTO tracked_positions(id,strategy_id,name,symbol,mode,account,created_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![
            position_id,
            input.strategy_id,
            name(&input.name)?,
            input.symbol,
            mode(input.mode),
            account,
            at
        ],
    )?;
    Ok(position_id)
}

pub(crate) async fn create_position(
    State(host): State<Host>,
    Body(mut input): Body<api::CreateTrackedPositionRequest>,
) -> Result<Json<api::TrackedPosition>> {
    input.symbol = market::underlying(&input.symbol)?;
    let session = host.session();
    let routing = if input.mode == api::TradeMode::Live {
        Some(
            host.new_trade_account(&session, input.strategy_id.as_deref())
                .await?,
        )
    } else {
        None
    };
    let _sign_ins = routing.as_ref().map(|_| host.sign_ins());
    if routing.is_some() && host.session().id != session.id {
        return Err(Failure::conflict(
            "The Schwab connection changed. Try again.",
        ));
    }
    host.0.db.write(|tx| {
        let account = if let Some((account, route)) = &routing {
            route.verify(tx, input.strategy_id.as_deref())?;
            Some(account.hash_value.as_str())
        } else {
            None
        };
        let position_id = add_position(tx, &input, account, now())?;
        position(tx, &position_id).map(Json)
    })
}

pub(crate) async fn save_position_strategy(
    State(host): State<Host>,
    Body(input): Body<api::SavePositionStrategyRequest>,
) -> Result<Json<api::TrackedPosition>> {
    host.0.db.write(|tx| {
        require_active(&position(tx, &input.position_id)?)?;
        check_strategy(tx, input.strategy_id.as_deref())?;
        tx.execute(
            "UPDATE tracked_positions SET strategy_id=?2 WHERE id=?1",
            params![input.position_id, input.strategy_id],
        )?;
        position(tx, &input.position_id).map(Json)
    })
}

fn owner(db: &Connection, id: &str) -> Result<Option<String>> {
    db.query_row(
        "SELECT account FROM tracked_positions WHERE id=?1",
        [id],
        |row| row.get(0),
    )
    .optional()?
    .ok_or_else(|| Failure::missing("Position not found"))
}

fn terminal_position(state: api::PositionState) -> bool {
    matches!(
        state,
        api::PositionState::Closed | api::PositionState::Expired | api::PositionState::Unfilled
    )
}

/// Positions listed under Closed can be read or reconciled, but cannot accept operator changes.
fn require_active(position: &api::TrackedPosition) -> Result<()> {
    if terminal_position(position.state) {
        return Err(Failure::conflict(
            "This position is read-only because it is closed",
        ));
    }
    Ok(())
}

fn compatible(
    db: &Connection,
    position: &api::TrackedPosition,
    ticket: &api::OrderTicket,
    trade: api::TradeMode,
    account: Option<&str>,
) -> Result<()> {
    require_active(position)?;
    if position.symbol != ticket.symbol
        || position.mode != trade
        || owner(db, &position.position_id)?.as_deref() != account
    {
        return Err(Failure::conflict(
            "Order and position must use the same underlying, trade mode, and account",
        ));
    }
    Ok(())
}

pub(crate) fn close_leg(instruction: api::Instruction) -> bool {
    matches!(
        instruction,
        api::Instruction::BuyToClose | api::Instruction::SellToClose
    )
}

pub(crate) fn infer_role(ticket: &api::OrderTicket) -> api::OrderRole {
    use api::OrderRole::*;
    let closing = ticket
        .legs
        .iter()
        .filter(|leg| close_leg(leg.instruction))
        .count();
    if closing == 0 {
        Opening
    } else if closing == ticket.legs.len() {
        Closing
    } else {
        Adjustment
    }
}

pub(crate) fn signed(instruction: api::Instruction, quantity: u32) -> i64 {
    let sign = match instruction {
        api::Instruction::BuyToOpen | api::Instruction::BuyToClose => 1,
        api::Instruction::SellToOpen | api::Instruction::SellToClose => -1,
    };
    i64::from(quantity) * sign
}

fn book_execution(
    positions: &mut BTreeMap<String, [i64; 2]>,
    symbol: &str,
    instruction: api::Instruction,
    quantity: u32,
) {
    use api::Instruction::*;
    let [long, short] = positions.entry(symbol.to_owned()).or_default();
    let quantity = i64::from(quantity);
    match instruction {
        BuyToOpen => *long += quantity,
        SellToClose => *long -= quantity,
        SellToOpen => *short += quantity,
        BuyToClose => *short -= quantity,
    }
}

fn check_role(ticket: &api::OrderTicket, order_role: api::OrderRole) -> Result<()> {
    let all_close = ticket.legs.iter().all(|leg| close_leg(leg.instruction));
    let any_close = ticket.legs.iter().any(|leg| close_leg(leg.instruction));
    if (order_role == api::OrderRole::Opening && any_close)
        || (order_role == api::OrderRole::Closing && !all_close)
    {
        return Err(Failure::invalid(
            "The opening or closing role must match every leg instruction",
        ));
    }
    Ok(())
}

fn reserves_close(order: &api::OrderSummary, includes: impl Fn(&str) -> bool) -> bool {
    !orders::terminal(order.status)
        && order
            .ticket
            .legs
            .iter()
            .any(|leg| close_leg(leg.instruction) && includes(&leg.symbol))
}

/// Refuses a close that exceeds recorded holdings after reserving still-working
/// closing orders. This is checked again within the order claim transaction.
fn check_close(position: &api::TrackedPosition, ticket: &api::OrderTicket) -> Result<()> {
    let closing: Vec<_> = ticket
        .legs
        .iter()
        .filter(|leg| close_leg(leg.instruction))
        .collect();
    if closing.is_empty() {
        return Ok(());
    }
    let contracts = position
        .contracts
        .as_ref()
        .ok_or_else(|| Failure::conflict("Position fills are incomplete"))?;
    let available: BTreeMap<_, _> = contracts
        .iter()
        .filter(|leg| !leg.expired)
        .map(|leg| (leg.symbol.as_str(), leg.quantity))
        .collect();
    let mut requested = BTreeMap::new();
    for leg in closing {
        let quantity = leg
            .quantity
            .checked_mul(ticket.quantity)
            .ok_or_else(Failure::internal)?;
        *requested.entry(leg.symbol.as_str()).or_insert(0) += signed(leg.instruction, quantity);
    }
    if position
        .orders
        .iter()
        .any(|entry| reserves_close(&entry.order, |symbol| requested.contains_key(symbol)))
    {
        return Err(Failure::conflict(
            "A closing order for this contract is still pending",
        ));
    }
    for (symbol, change) in requested {
        let held = available.get(symbol).copied().unwrap_or(0);
        if held.signum() == change.signum() || held.unsigned_abs() < change.unsigned_abs() {
            return Err(Failure::conflict(
                "Closing quantity exceeds the position's recorded holdings",
            ));
        }
    }
    Ok(())
}

/// Warns when the ticket opens a contract its position holds on the other side,
/// or may hold. That is allowed, and leaves both sides open at the broker.
pub(crate) fn holding_warning(
    host: &Host,
    position_id: &str,
    ticket: &api::OrderTicket,
) -> Result<Option<&'static str>> {
    let Some(contracts) = host.0.db.read(|db| position(db, position_id))?.contracts else {
        return Ok(Some(
            "Some fills of this position are unresolved, so this order was not checked against what it holds",
        ));
    };
    let opposed = ticket.legs.iter().any(|leg| {
        !close_leg(leg.instruction)
            && contracts.iter().any(|held| {
                held.symbol == leg.symbol
                    && held.quantity.signum() != signed(leg.instruction, 1).signum()
            })
    });
    Ok(opposed.then_some(
        "This order opens a contract the position holds on the other side. Use a closing leg to reduce the position.",
    ))
}

/// Checks the optional assignment and returns the applicable strategy ID.
/// Closing legs on an assigned order must fit the position's recorded inventory.
/// `apart` are orders of the position that trade none of the contracts it closes.
pub(crate) fn validate(
    db: &Connection,
    intent: &api::TradeIntent,
    ticket: &api::OrderTicket,
    account: Option<&str>,
    apart: &[String],
) -> Result<Option<String>> {
    if let Some(role) = intent.role {
        check_role(ticket, role)?;
    }
    check_strategy(db, intent.strategy_id.as_deref())?;
    if let Some(position_id) = &intent.position_id {
        let mut position = position(db, position_id)?;
        if !apart.is_empty() {
            position
                .orders
                .retain(|entry| !apart.contains(&entry.order.order_id));
            let (without_batch, contracts) = inventory(&position.orders, Utc::now());
            position.contracts = contracts;
            // A batch can temporarily close its own position before opening other contracts.
            if terminal_position(position.state) {
                position.state = without_batch;
            }
        }
        compatible(db, &position, ticket, intent.mode, account)?;
        if intent.strategy_id.is_some() && position.strategy_id != intent.strategy_id {
            return Err(Failure::conflict(
                "The selected position belongs to a different strategy",
            ));
        }
        check_close(&position, ticket)?;
        return Ok(position.strategy_id);
    }
    if intent.mode == api::TradeMode::Paper {
        if intent.strategy_id.is_none() {
            return Err(Failure::invalid(
                "Select a strategy or position for the paper order",
            ));
        }
        if infer_role(ticket) != api::OrderRole::Opening
            || intent
                .role
                .is_some_and(|role| role != api::OrderRole::Opening)
        {
            return Err(Failure::invalid(
                "Select an existing paper position for an adjustment or closing order",
            ));
        }
    }
    Ok(intent.strategy_id.clone())
}

pub(crate) fn validate_in_store(
    host: &Host,
    intent: &api::TradeIntent,
    ticket: &api::OrderTicket,
    account: Option<&str>,
) -> Result<Option<String>> {
    host.0
        .db
        .read(|db| validate(db, intent, ticket, account, &[]))
}

/// Returns the broker account recorded at position creation.
pub(crate) fn live_position_account(host: &Host, id: &str) -> Result<String> {
    host.0.db.read(|db| {
        let account: Option<Option<String>> = db
            .query_row(
                "SELECT account FROM tracked_positions WHERE id=?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        account
            .ok_or_else(|| Failure::missing("Position not found"))?
            .ok_or_else(|| Failure::conflict("The position uses a different trade mode"))
    })
}

fn assign(
    db: &Connection,
    position_id: &str,
    order_id: &str,
    order_role: api::OrderRole,
) -> Result<()> {
    db.execute(
        "INSERT INTO position_orders(order_id,position_id,role) VALUES(?1,?2,?3)
         ON CONFLICT(order_id) DO UPDATE SET position_id=excluded.position_id,role=excluded.role",
        params![order_id, position_id, role(order_role)],
    )?;
    Ok(())
}

/// Creates a position named after its strategy, or else its symbol.
pub(crate) fn new_position(
    db: &Connection,
    symbol: &str,
    mode: api::TradeMode,
    strategy_id: Option<&str>,
    account: Option<&str>,
    at: i64,
) -> Result<String> {
    let name = match strategy_id {
        Some(id) => db.query_row("SELECT name FROM strategies WHERE id=?1", [id], |row| {
            row.get(0)
        })?,
        None => symbol.trim_start_matches('$').to_owned(),
    };
    add_position(
        db,
        &api::CreateTrackedPositionRequest {
            name,
            symbol: symbol.to_owned(),
            mode,
            strategy_id: strategy_id.map(Into::into),
        },
        account,
        at,
    )
}

/// Links the selected position, or creates one for a standalone paper opening.
/// The caller has validated the ticket in the same transaction.
pub(crate) fn record(
    db: &Connection,
    order: &api::OrderSummary,
    at: i64,
) -> Result<Option<String>> {
    let position_id = match (&order.position_id, order.trade_mode) {
        (Some(id), _) => id.clone(),
        (None, api::TradeMode::Live) => return Ok(None),
        (None, api::TradeMode::Paper) => new_position(
            db,
            &order.ticket.symbol,
            api::TradeMode::Paper,
            order.strategy_id.as_deref(),
            None,
            at,
        )?,
    };
    let role = order
        .order_role
        .unwrap_or_else(|| infer_role(&order.ticket));
    assign(db, &position_id, &order.order_id, role)?;
    Ok(Some(position_id))
}

/// Reads a position link and its current strategy and role.
pub(crate) fn assignment(
    db: &Connection,
    order_id: &str,
) -> Result<Option<(String, Option<String>, api::OrderRole)>> {
    let row: Option<(String, Option<String>, String)> = db
        .query_row(
            "SELECT p.position_id,t.strategy_id,p.role FROM position_orders p
             JOIN tracked_positions t ON t.id=p.position_id WHERE p.order_id=?1",
            [order_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    row.map(|(id, strategy, role)| Ok((id, strategy, read_role(&role)?)))
        .transpose()
}

/// Moving an order must preserve the source position's closing reservations and fills.
fn check_move(db: &Connection, order: &api::OrderSummary, target_id: &str) -> Result<()> {
    let Some(source_id) = order.position_id.as_deref().filter(|id| *id != target_id) else {
        return Ok(());
    };
    let source = position(db, source_id)?;
    require_active(&source)?;
    let Some(filled) = orders::confirmed_packages(order).filter(|_| orders::terminal(order.status))
    else {
        return Err(Failure::conflict(
            "Wait for the order to settle before moving it to another position",
        ));
    };
    if filled == 0 {
        return Ok(());
    }
    if source.orders.iter().any(|entry| {
        (!orders::terminal(entry.order.status)
            || orders::confirmed_packages(&entry.order) != Some(0))
            && entry.order.ticket.legs.iter().any(|leg| {
                close_leg(leg.instruction)
                    && order
                        .ticket
                        .legs
                        .iter()
                        .any(|moved| moved.symbol == leg.symbol)
            })
    }) {
        return Err(Failure::conflict(
            "This order's fills are reserved or used by a closing order in the source position",
        ));
    }
    Ok(())
}

pub(crate) async fn assign_order(
    State(host): State<Host>,
    Body(input): Body<api::AssignOrderRequest>,
) -> Result<Json<api::TrackedPosition>> {
    host.0.db.write(|tx| {
        let order = orders::read_summary(tx, &input.order_id)?;
        let target = position(tx, &input.position_id)?;
        let account = tx
            .query_row(
                "SELECT account FROM broker_links WHERE order_id=?1
             UNION SELECT account FROM order_intents WHERE id=?1",
                [&order.order_id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten();
        compatible(
            tx,
            &target,
            &order.ticket,
            order.trade_mode,
            account.as_deref(),
        )?;
        let role = input
            .role
            .or(order.order_role)
            .unwrap_or_else(|| infer_role(&order.ticket));
        check_role(&order.ticket, role)?;
        check_move(tx, &order, &input.position_id)?;
        assign(tx, &input.position_id, &input.order_id, role)?;
        position(tx, &input.position_id).map(Json)
    })
}

pub(crate) async fn positions(State(host): State<Host>) -> Result<Json<Vec<api::TrackedPosition>>> {
    orders::refresh_positions(&host).await;
    let mut positions = host.0.db.read(|db| {
        let mut query =
            db.prepare("SELECT id FROM tracked_positions ORDER BY created_at DESC,id")?;
        query
            .query_map([], |row| row.get::<_, String>(0))?
            .map(|id| position(db, &id?))
            .collect::<Result<Vec<_>>>()
    })?;
    valuation::mark_all(&host, &mut positions).await;
    Ok(Json(positions))
}

pub(crate) fn position(db: &Connection, id: &str) -> Result<api::TrackedPosition> {
    let mut result = db
        .query_row(
            "SELECT strategy_id,name,symbol,mode,created_at FROM tracked_positions WHERE id=?1",
            [id],
            |row| {
                let mode = if row.get::<_, String>(3)? == "live" {
                    api::TradeMode::Live
                } else {
                    api::TradeMode::Paper
                };
                Ok(api::TrackedPosition {
                    position_id: id.to_owned(),
                    strategy_id: row.get(0)?,
                    name: row.get(1)?,
                    symbol: row.get(2)?,
                    mode,
                    created_at: row.get(4)?,
                    state: api::PositionState::Pending,
                    contracts: None,
                    orders: Vec::new(),
                    closing_orders: Vec::new(),
                    summary: api::PositionSummary::default(),
                })
            },
        )
        .optional()?
        .ok_or_else(|| Failure::missing("Position not found"))?;
    result.orders = position_orders(db, id)?;
    (result.state, result.contracts) = inventory(&result.orders, Utc::now());
    valuation::summarize(&mut result, now());
    Ok(result)
}

fn position_orders(db: &Connection, id: &str) -> Result<Vec<api::PositionOrder>> {
    // A Paper batch books its orders at one time, so the row keeps their order.
    let mut query = db.prepare(
        "SELECT p.order_id,p.role FROM position_orders p JOIN order_history h ON h.id=p.order_id
         WHERE p.position_id=?1 ORDER BY h.entered_at,p.rowid",
    )?;
    query
        .query_map([id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .map(|row| {
            let (order_id, role) = row?;
            Ok(valuation::position_order(
                read_role(&role)?,
                orders::read_summary(db, &order_id)?,
            ))
        })
        .collect()
}

/// Confirmed non-flat holdings and the count of positions with unknown inventory.
pub(crate) fn capture_inventory(
    db: &Connection,
    at: DateTime<Utc>,
) -> Result<(BTreeMap<String, Vec<api::PositionContract>>, usize)> {
    let mut statement = db.prepare("SELECT DISTINCT position_id FROM position_orders")?;
    let mut positions = BTreeMap::new();
    let mut unknown = 0;
    for id in statement.query_map([], |row| row.get::<_, String>(0))? {
        let id = id?;
        match held_contracts(db, &id, at)? {
            Some(legs) if !legs.is_empty() => {
                positions.insert(id, legs);
            }
            Some(_) => {}
            None => unknown += 1,
        }
    }
    Ok((positions, unknown))
}

/// Open, parseable option contracts in the position's confirmed local fills.
pub(crate) fn held_contracts(
    db: &Connection,
    id: &str,
    at: DateTime<Utc>,
) -> Result<Option<Vec<api::PositionContract>>> {
    Ok(inventory(&position_orders(db, id)?, at).1.map(|mut legs| {
        legs.retain(|leg| !leg.expired && leg.contract.is_some());
        legs
    }))
}

/// Builds inventory from whole-package fills. When the broker supplies
/// executions, their leg totals must confirm every counted package.
pub(crate) fn inventory(
    entries: &[api::PositionOrder],
    clock: DateTime<Utc>,
) -> (api::PositionState, Option<Vec<api::PositionContract>>) {
    use api::{PositionState, SubmissionState};
    let mut quantities = BTreeMap::new();
    let mut executed = false;
    let mut pending = false;
    for entry in entries {
        let order = &entry.order;
        if order.submission_state == SubmissionState::Unknown {
            return (PositionState::Unknown, None);
        }
        pending |= !orders::terminal(order.status);
        let Some(filled) = orders::confirmed_packages(order) else {
            return (PositionState::Unknown, None);
        };
        if filled == 0 {
            continue;
        }
        executed = true;
        for leg in &order.ticket.legs {
            let Some(quantity) = leg.quantity.checked_mul(filled) else {
                return (PositionState::Unknown, None);
            };
            book_execution(&mut quantities, &leg.symbol, leg.instruction, quantity);
        }
    }
    if quantities
        .values()
        .any(|[long, short]| *long < 0 || *short < 0)
    {
        return (PositionState::Unknown, None);
    }
    let today = clock.with_timezone(&New_York).date_naive().to_string();
    let contracts: Vec<_> = quantities
        .into_iter()
        .map(|(symbol, [long, short])| (symbol, long - short))
        .filter(|(_, quantity)| *quantity != 0)
        .map(|(symbol, quantity)| {
            let contract = market::contract(&symbol, None, None).ok();
            let expired = contract.as_ref().is_some_and(|contract| {
                contract.expiration.settlement_at.map_or_else(
                    || contract.expiration.key.date < today,
                    |settlement| settlement <= clock.timestamp_millis(),
                )
            });
            let closing_leg = u32::try_from(quantity.unsigned_abs())
                .ok()
                .filter(|_| contract.is_some() && !expired)
                .map(|contracts| api::OrderLeg {
                    symbol: symbol.clone(),
                    quantity: contracts,
                    instruction: if quantity > 0 {
                        api::Instruction::SellToClose
                    } else {
                        api::Instruction::BuyToClose
                    },
                });
            api::PositionContract {
                symbol,
                quantity,
                contract,
                expired,
                closing_leg,
            }
        })
        .collect();
    let state = if !contracts.is_empty() && !pending && contracts.iter().all(|leg| leg.expired) {
        PositionState::Expired
    } else if !contracts.is_empty() {
        PositionState::Open
    } else if executed && !pending {
        PositionState::Closed
    } else if !entries.is_empty() && !pending {
        PositionState::Unfilled
    } else {
        PositionState::Pending
    };
    (state, Some(contracts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn opening(symbol: &str, status: &str, filled: u32) -> api::PositionOrder {
        serde_json::from_value(json!({
            "role": "opening", "order": {
                "orderId": "ord_fixture", "submissionState": "accepted",
                "status": status, "filledQuantity": filled, "fills": [],
                "ticket": {
                    "symbol": "$SPX", "quantity": 2, "timeInForce": "day",
                    "limit": {"effect": "debit", "price": 10_000},
                    "legs": [{"symbol": symbol, "quantity": 1, "instruction": "buyToOpen"}]
                }
            }
        }))
        .unwrap()
    }

    #[test]
    fn an_expired_holding_keeps_its_recorded_contract_without_offering_a_close() {
        let clock = "2026-12-25T19:00:00Z".parse().unwrap();
        let past = opening("SPXW  240119C05000000", "filled", 2);
        let (state, contracts) = inventory(std::slice::from_ref(&past), clock);
        assert_eq!(state, api::PositionState::Expired);
        let contracts = contracts.unwrap();
        assert_eq!(contracts[0].quantity, 2);
        assert!(contracts[0].expired);
        assert!(contracts[0].closing_leg.is_none());

        let future = opening("SPXW  300118C05000000", "filled", 2);
        let (state, contracts) = inventory(&[past, future], clock);
        assert_eq!(state, api::PositionState::Open);
        assert_eq!(
            contracts
                .unwrap()
                .iter()
                .filter(|leg| leg.closing_leg.is_some())
                .count(),
            1
        );
    }

    #[test]
    fn terminal_opening_orders_with_zero_fills_are_unfilled() {
        let clock = "2026-12-25T19:00:00Z".parse().unwrap();
        for status in ["rejected", "canceled", "expired"] {
            let order = opening("SPXW  300118C05000000", status, 0);
            assert_eq!(
                inventory(&[order], clock),
                (api::PositionState::Unfilled, Some(Vec::new()))
            );
        }
    }
}
