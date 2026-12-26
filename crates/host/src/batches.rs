//! Several orders reviewed as one trade and sent one after another.
//!
//! Schwab takes at most four legs an order, so a wider trade needs several. It
//! fills each on its own. In Paper a batch is booked whole or not at all. In
//! Live the orders are sent in turn, and sending stops at the first one Schwab
//! has not accepted.

use std::collections::{BTreeMap, VecDeque};

use axum::{Json, extract::State};
use griddle_api as api;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use tracing::Instrument;

use crate::{
    Body, Failure, Host, Result, analysis, now, orders,
    storage::{decode, json},
    trades, valuation,
};

const UNSENT: &str = "This order was not sent";
const STOPPED: &str = "Not sent, because an earlier order was not accepted";

/// What submitting needs of a reviewed batch.
#[derive(Serialize, Deserialize)]
struct Batch {
    previews: Vec<String>,
    symbol: String,
    mode: api::TradeMode,
    strategy_id: Option<String>,
    position_id: Option<String>,
}

/// Refuses orders that would work against each other. A contract can be in
/// several orders only when all of them open it on the same side. One that
/// closes it reserves it, and one on the other side would undo the first.
pub(crate) fn check_together<'a>(
    tickets: impl ExactSizeIterator<Item = &'a api::OrderTicket>,
) -> Result<()> {
    if !(1..=api::MAX_BATCH_ORDERS).contains(&tickets.len()) {
        return Err(Failure::invalid("A batch has one to eight orders"));
    }
    let mut seen = BTreeMap::new();
    for (order, ticket) in tickets.enumerate() {
        for leg in &ticket.legs {
            let (first, instruction) = *seen
                .entry(leg.symbol.as_str())
                .or_insert((order, leg.instruction));
            if first != order
                && (instruction != leg.instruction || trades::close_leg(leg.instruction))
            {
                return Err(Failure::invalid(
                    "Two of the orders trade the same contract against each other. Put it in one of them.",
                ));
            }
        }
    }
    Ok(())
}

pub(crate) async fn analyze(
    State(host): State<Host>,
    Body(request): Body<api::AnalyzeBatchRequest>,
) -> Result<Json<api::AnalyzeResponse>> {
    let options = analysis::scenario(
        request.iv_multiplier,
        request.date_percent,
        request.range_percent,
        request.table,
    )?;
    let session = host.session();
    let symbol = crate::market::underlying(&request.symbol)?;
    let drafts = valuation::Drafts::read(&session, &symbol, request.drafts)
        .await?
        .ok_or_else(|| Failure::invalid("A batch has one to eight orders"))?;
    drafts.value(&session, &symbol, options).await.map(Json)
}

pub(crate) async fn preview(
    State(host): State<Host>,
    Body(request): Body<api::BatchPreviewRequest>,
) -> Result<Json<api::BatchPreviewResponse>> {
    let tickets = request
        .tickets
        .into_iter()
        .map(|ticket| Ok(analysis::normalize(ticket)?.api))
        .collect::<Result<Vec<_>>>()?;
    check_together(tickets.iter())?;
    let symbol = tickets[0].symbol.clone();
    if tickets.iter().any(|ticket| ticket.symbol != symbol) {
        return Err(Failure::invalid(
            "Every order of a batch must have the same underlying",
        ));
    }
    if request.position_id.is_none()
        && tickets
            .iter()
            .any(|ticket| trades::infer_role(ticket) != api::OrderRole::Opening)
    {
        return Err(Failure::invalid(
            "Select a position to adjust or close it with several orders",
        ));
    }
    let mut previews = Vec::with_capacity(tickets.len());
    for ticket in &tickets {
        let trade = api::TradeIntent {
            mode: request.mode,
            role: Some(trades::infer_role(ticket)),
            strategy_id: request.strategy_id.clone(),
            position_id: request.position_id.clone(),
        };
        let input = api::OrderPreviewRequest {
            ticket: ticket.clone(),
            trade,
        };
        previews.push(orders::preview(State(host.clone()), Body(input)).await?.0);
    }
    let cost = previews
        .iter()
        .map(|preview| preview.net_debit_cents)
        .sum::<Option<i64>>();
    let contracts = valuation::ordered(tickets.iter())
        .ok_or_else(|| Failure::invalid("Order quantity overflow"))?;
    let whole = analysis::holdings(&symbol, &contracts)
        .ok_or_else(|| Failure::invalid("Order quantity overflow"))?;
    let mut options = analysis::scenario(None, None, None, None)?;
    options.chart = false;
    options.cost = valuation::paid(cost);
    let value = analysis::evaluate(&host.session(), &whole, options).await?;
    let held = match &request.position_id {
        Some(id) => host.0.db.read(|db| trades::position(db, id))?.contracts,
        None => None,
    };
    let held: Vec<_> = held
        .into_iter()
        .flatten()
        .filter(|contract| !contract.expired)
        .map(|contract| api::NetContract {
            symbol: contract.symbol,
            quantity: contract.quantity,
        })
        .collect();

    let created_at = now();
    let response = api::BatchPreviewResponse {
        batch_id: trades::id("batch"),
        created_at,
        expires_at: soonest(&previews, |preview| preview.expires_at),
        review_expires_at: soonest(&previews, |preview| preview.review_expires_at),
        warnings: if request.mode == api::TradeMode::Live {
            warnings(&held, &tickets)
        } else {
            Vec::new()
        },
        net_debit_cents: cost,
        max_profit: value.max_profit,
        max_loss: value.max_loss,
        estimated: value.estimated,
        orders: previews,
    };
    let batch = Batch {
        previews: response
            .orders
            .iter()
            .map(|preview| preview.preview_id.clone())
            .collect(),
        symbol,
        mode: request.mode,
        strategy_id: response.orders[0].trade.strategy_id.clone(),
        position_id: request.position_id,
    };
    host.0.db.write(|tx| {
        tx.execute(
            "INSERT INTO order_batches(id,body) VALUES(?1,?2)",
            params![response.batch_id, json(&batch)?],
        )?;
        Ok(())
    })?;
    Ok(Json(response))
}

fn soonest(
    previews: &[api::OrderPreviewResponse],
    at: impl Fn(&api::OrderPreviewResponse) -> i64,
) -> i64 {
    previews.iter().map(at).min().unwrap_or(0)
}

/// What Live orders risk by being filled apart, in a position that holds `held`.
fn warnings(held: &[api::NetContract], tickets: &[api::OrderTicket]) -> Vec<String> {
    let mut warnings = Vec::new();
    if tickets.len() < 2 {
        return warnings;
    }
    warnings.push(
        "Schwab fills each order on its own. Some may fill while others wait or are refused."
            .into(),
    );
    let uncovered = |orders: &[api::OrderTicket]| {
        let mut after = held.to_vec();
        after.extend(valuation::ordered(orders.iter()).unwrap_or_default());
        valuation::uncovered(&after)
    };
    // Those that sell more calls than they buy can all fill before the others.
    let sells = |ticket: &api::OrderTicket| {
        valuation::ordered(std::iter::once(ticket))
            .is_some_and(|contracts| valuation::uncovered(&contracts))
    };
    let first: Vec<_> = tickets
        .iter()
        .filter(|ticket| sells(ticket))
        .cloned()
        .collect();
    if !uncovered(&[]) && uncovered(&first) && !uncovered(tickets) {
        for (index, ticket) in tickets.iter().enumerate() {
            if sells(ticket) {
                warnings.push(format!(
                    "Order {} has unlimited risk until the others fill",
                    index + 1
                ));
            }
        }
    }
    warnings
}

/// The key of one order's claim. A batch never claims an order twice.
fn order_key(batch: &str, index: usize) -> String {
    format!("{batch}-{index}")
}

pub(crate) async fn submit(
    State(host): State<Host>,
    Body(input): Body<api::SubmitBatchRequest>,
) -> Result<Json<api::SubmitBatchResponse>> {
    orders::check_key(&input.idempotency_key)?;
    // The rest is still sent when the caller stops waiting.
    tokio::spawn(send(host, input).in_current_span())
        .await
        .map_err(|_| Failure::internal())?
        .map(Json)
}

/// Books and sends a batch once. A repeat with the same key reads what became
/// of each order and sends nothing.
async fn send(host: Host, input: api::SubmitBatchRequest) -> Result<api::SubmitBatchResponse> {
    let _sending = host.0.batches.lock().await;
    let session = host.session();
    let id = input.batch_id.as_str();
    let accepted_at = now();
    // `earlier` has the ID of each order before this one.
    let claim = |tx: &Connection, batch: &Batch, position: &str, earlier: &[String]| {
        let index = earlier.len();
        let request = api::SubmitOrderRequest {
            preview_id: batch.previews[index].clone(),
            idempotency_key: order_key(id, index),
        };
        let batch = orders::Accepted {
            position,
            at: accepted_at,
            earlier,
        };
        orders::claim(tx, &session, &request, Some(&batch))
    };
    let started = host.0.db.write(|tx| {
        let earlier: Option<String> = tx
            .query_row(
                "SELECT id FROM order_batches WHERE idempotency_key=?1",
                [&input.idempotency_key],
                |row| row.get(0),
            )
            .optional()?;
        if earlier.as_deref().is_some_and(|earlier| earlier != id) {
            return Err(Failure::conflict(
                "Idempotency key belongs to another preview",
            ));
        }
        let (body, submitted): (String, bool) = tx
            .query_row(
                "SELECT body, idempotency_key IS NOT NULL FROM order_batches WHERE id=?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| Failure::missing("Preview not found"))?;
        if earlier.is_some() {
            return Ok(None);
        }
        if submitted {
            return Err(Failure::conflict("Preview already submitted"));
        }
        let batch: Batch = decode(&body)?;
        let position = match &batch.position_id {
            Some(position) => position.clone(),
            None => trades::new_position(
                tx,
                &batch.symbol,
                batch.mode,
                batch.strategy_id.as_deref(),
                orders::preview_account(tx, &batch.previews[0])?.as_deref(),
                now(),
            )?,
        };
        tx.execute(
            "UPDATE order_batches SET idempotency_key=?2, position_id=?3 WHERE id=?1",
            params![id, input.idempotency_key, position],
        )?;
        // A refusal of any order leaves nothing behind, not even the position.
        let first = claim(tx, &batch, &position, &[])?;
        let mut booked = vec![first.summary.order_id.clone()];
        let mut claims = VecDeque::from([first]);
        if batch.mode == api::TradeMode::Live {
            tx.execute_batch("SAVEPOINT rehearsal")?;
        }
        while booked.len() < batch.previews.len() {
            let next = claim(tx, &batch, &position, &booked)?;
            booked.push(next.summary.order_id.clone());
            claims.push_back(next);
        }
        if batch.mode == api::TradeMode::Live {
            // Each is claimed again just before it is sent.
            tx.execute_batch("ROLLBACK TO rehearsal; RELEASE rehearsal")?;
            claims.truncate(1);
        }
        Ok(Some((batch, position, claims)))
    })?;
    if let Some((batch, position, mut claims)) = started {
        let mut booked = Vec::new();
        for (index, preview) in batch.previews.iter().enumerate() {
            let claimed = match claims.pop_front() {
                Some(claimed) => claimed,
                None => match host.0.db.write(|tx| claim(tx, &batch, &position, &booked)) {
                    Ok(claimed) => claimed,
                    Err(Failure(_, _, reason)) => {
                        stop(&host, id, reason);
                        break;
                    }
                },
            };
            booked.push(claimed.summary.order_id.clone());
            // A failure to record the outcome leaves the order's own state to tell.
            let mut sent = orders::deliver(host.clone(), session.clone(), claimed, preview).await;
            if batch.mode == api::TradeMode::Paper || index + 1 == batch.previews.len() {
                continue;
            }
            if let Ok(order) = &sent
                && orders::stands(order)
            {
                sent = orders::reread(&host, &session, order.clone()).await;
            }
            if !sent.is_ok_and(|order| orders::stands(&order)) {
                stop(&host, id, STOPPED);
                break;
            }
        }
    }
    host.0.db.read(|db| outcome(db, id))
}

/// Keeps why the first order not sent was not. Failing to only costs the reason.
fn stop(host: &Host, id: &str, reason: &str) {
    let _ = host.0.db.write(|tx| {
        tx.execute(
            "UPDATE order_batches SET stopped=?2 WHERE id=?1",
            [id, reason],
        )?;
        Ok(())
    });
}

/// Reads what became of each order.
fn outcome(db: &Connection, id: &str) -> Result<api::SubmitBatchResponse> {
    let (body, position_id, stopped): (String, String, Option<String>) = db.query_row(
        "SELECT body,position_id,stopped FROM order_batches WHERE id=?1",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let batch: Batch = decode(&body)?;
    let mut reason = stopped.as_deref().unwrap_or(UNSENT);
    let orders = (0..batch.previews.len())
        .map(|index| {
            if let Some(order) = orders::claimed(db, &order_key(id, index))? {
                return Ok(api::BatchOrder::Sent {
                    order: Box::new(order),
                });
            }
            let unsent = api::BatchOrder::Unsent {
                reason: reason.into(),
            };
            if stopped.is_some() {
                reason = STOPPED;
            }
            Ok(unsent)
        })
        .collect::<Result<_>>()?;
    Ok(api::SubmitBatchResponse {
        position_id,
        orders,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use api::Instruction::{self, BuyToClose, BuyToOpen, SellToClose, SellToOpen};

    const A: &str = "SPXW  300118C05000000";
    const B: &str = "SPXW  300118C05100000";

    fn ticket(legs: &[(&str, Instruction)]) -> api::OrderTicket {
        api::OrderTicket {
            symbol: "$SPX".into(),
            quantity: 1,
            limit: None,
            execution: None,
            stop_price: None,
            time_in_force: api::TimeInForce::Day,
            legs: legs
                .iter()
                .map(|(symbol, instruction)| api::OrderLeg {
                    symbol: (*symbol).into(),
                    quantity: 1,
                    instruction: *instruction,
                })
                .collect(),
        }
    }

    #[test]
    fn a_contract_is_shared_only_by_orders_that_open_the_same_side() {
        let fits = |orders: &[&[(&str, Instruction)]]| {
            let tickets: Vec<_> = orders.iter().map(|legs| ticket(legs)).collect();
            check_together(tickets.iter()).is_ok()
        };
        assert!(fits(&[&[(A, BuyToOpen)], &[(B, SellToOpen)]]));
        assert!(fits(&[&[(A, BuyToOpen)], &[(A, BuyToOpen)]]));
        assert!(!fits(&[&[(A, BuyToOpen)], &[(A, SellToOpen)]]));
        // The first close would reserve what the second needs.
        assert!(!fits(&[&[(A, BuyToClose)], &[(A, BuyToClose)]]));
        assert!(!fits(&[&[(A, BuyToClose)], &[(A, BuyToOpen)]]));
        // A single order's own legs are its own business.
        assert!(fits(&[&[(A, BuyToClose), (A, BuyToOpen)]]));
        assert!(!fits(&[]));
        let nine: Vec<&[(&str, Instruction)]> = vec![&[(A, BuyToOpen)]; 9];
        assert!(!fits(&nine));
        assert!(fits(&nine[..8]));
    }

    #[test]
    fn an_order_that_uncovers_a_short_call_until_another_fills_is_named() {
        let risky = |held: &[(&str, i64)], orders: &[&[(&str, Instruction)]]| -> Vec<usize> {
            let held: Vec<_> = held
                .iter()
                .map(|(symbol, quantity)| api::NetContract {
                    symbol: (*symbol).into(),
                    quantity: *quantity,
                })
                .collect();
            let tickets: Vec<_> = orders.iter().map(|legs| ticket(legs)).collect();
            let warnings = warnings(&held, &tickets);
            (1..=orders.len())
                .filter(|order| {
                    let named = format!("Order {order} has unlimited risk");
                    warnings.iter().any(|warning| warning.starts_with(&named))
                })
                .collect()
        };
        let none: [usize; 0] = [];
        let long = &[(A, BuyToOpen)][..];
        let short = &[(B, SellToOpen)][..];
        assert_eq!(risky(&[], &[long, short]), [2]);
        // Selling a call that is held leaves nothing short.
        assert_eq!(
            risky(&[(A, 1)], &[&[(A, SellToClose)], &[(B, BuyToOpen)]]),
            none
        );
        assert_eq!(
            risky(&[(A, 1)], &[short, &[("SPXW  300118P05000000", BuyToOpen)]]),
            none
        );
        // Closing the long side of a spread first does.
        let spread = &[(A, 1), (B, -1)];
        assert_eq!(
            risky(spread, &[&[(A, SellToClose)], &[(B, BuyToClose)]]),
            [1]
        );
        // The call held covers either sale, and not both.
        let (other, cover) = ("SPXW  300118C05200000", "SPXW  300118C05300000");
        assert_eq!(
            risky(
                &[(A, 1)],
                &[short, &[(other, SellToOpen)], &[(cover, BuyToOpen)]]
            ),
            [1, 2]
        );
        // The others do not cover this one.
        assert_eq!(risky(&[], &[short, &[(A, SellToOpen)]]), none);
    }
}
