use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use axum::{Json, extract::State, http::StatusCode};
use chrono::{DateTime, Utc};
use griddle_api as api;
use griddle_core as core;
use griddle_schwab as broker;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use tracing::{Instrument, Span, field::Empty};
use uuid::Uuid;

use crate::{
    Body, Failure, Host, Params, Result, analysis,
    jobs::{self, Attempt, Log, Report},
    market, now,
    session::Session,
    storage::{decode, json},
};

const PREVIEW_MS: i64 = 60_000;
const REVIEW_MS: i64 = 30_000;
const HISTORY_CAP: u32 = 1_000;
const SCAN_CLOCK_SKEW_MS: i64 = 24 * 60 * 60 * 1_000;
const ADOPTION_LOOKBACK_MS: i64 = 2 * 60 * 1_000;
pub(crate) const TRACKING_INTERVAL: Duration = Duration::from_secs(15);
const LINKED_READS_PER_REFRESH: usize = 8;
const SIGN_IN_NEEDED: &str = "Sign-in needed";

/// The broker reads of one refresh that failed, by why. `log` hears of them
/// when the refresh ends, even one that is cut off.
struct Failures {
    log: Log,
    reasons: BTreeMap<String, usize>,
    sign_in: bool,
}

impl Drop for Failures {
    fn drop(&mut self) {
        for (reason, count) in &self.reasons {
            self.log.error(format!("Failed reads: {count}, {reason}"));
        }
    }
}

impl Failures {
    fn add(&mut self, error: &broker::Error) {
        self.sign_in |= matches!(error, broker::Error::AuthorizationRequired);
        *self.reasons.entry(jobs::reason(error)).or_default() += 1;
    }

    fn count(&self) -> usize {
        self.reasons.values().sum()
    }
}

#[derive(Default)]
pub(crate) struct Tracking {
    last_refresh: Option<tokio::time::Instant>,
    last_link: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Preview {
    response: api::OrderPreviewResponse,
    /// The token session it was made under. A later token may be another account's.
    #[serde(default)]
    session: String,
    account: Option<String>,
    order_type: OrderType,
}

fn preview_warnings(limit: &api::OrderLimit, market: Option<&api::PackageMarket>) -> Vec<String> {
    use api::PriceEffect::{Credit, Debit};
    let Some(market) = market else {
        return vec!["Could not check against market with the available quotes".into()];
    };
    let mut warnings = Vec::new();
    let opposite = matches!(
        (limit.effect, market.mid.effect),
        (Debit, Credit) | (Credit, Debit)
    );
    if opposite {
        warnings
            .push("The limit's debit or credit direction is opposite the market midpoint".into());
    }
    if core::limit_far_from_mid(limit.price, market.mid.price, opposite, api::PRICE_SCALE) {
        warnings.push("The limit is far from the market midpoint".into());
    }
    warnings
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum OrderType {
    Limit,
    NetDebit,
    NetCredit,
    NetZero,
}

impl From<core::OrderType> for OrderType {
    fn from(value: core::OrderType) -> Self {
        match value {
            core::OrderType::Limit => Self::Limit,
            core::OrderType::NetDebit => Self::NetDebit,
            core::OrderType::NetCredit => Self::NetCredit,
            core::OrderType::NetZero => Self::NetZero,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
enum Persisted {
    Ready,
    DryRun,
    Sending {
        attempted_at: i64,
    },
    Unknown {
        attempted_at: i64,
        first_absence: Option<i64>,
    },
    Accepted {
        broker_id: i64,
    },
    Rejected,
    Absent,
}

impl From<core::Submission> for Persisted {
    fn from(state: core::Submission) -> Self {
        use core::Submission as S;
        match state {
            S::Ready => Self::Ready,
            S::DryRun => Self::DryRun,
            S::Sending { attempted_at } => Self::Sending { attempted_at },
            S::Unknown {
                attempted_at,
                first_absence,
            } => Self::Unknown {
                attempted_at,
                first_absence,
            },
            S::Accepted { broker_id } => Self::Accepted { broker_id },
            S::Rejected => Self::Rejected,
            S::Absent => Self::Absent,
        }
    }
}

impl From<Persisted> for core::Submission {
    fn from(state: Persisted) -> Self {
        use Persisted as S;
        match state {
            S::Ready => Self::Ready,
            S::DryRun => Self::DryRun,
            S::Sending { attempted_at } => Self::Sending { attempted_at },
            S::Unknown {
                attempted_at,
                first_absence,
            } => Self::Unknown {
                attempted_at,
                first_absence,
            },
            S::Accepted { broker_id } => Self::Accepted { broker_id },
            S::Rejected => Self::Rejected,
            S::Absent => Self::Absent,
        }
    }
}

impl Persisted {
    fn phase(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::DryRun => "dry",
            Self::Sending { .. } => "sending",
            Self::Unknown { .. } => "unknown",
            Self::Accepted { .. } => "accepted",
            Self::Rejected => "rejected",
            Self::Absent => "absent",
        }
    }

    fn apply(self, summary: &mut api::OrderSummary) {
        self.apply_state(summary);
        summary.cancelable = cancelable(summary);
    }

    fn apply_state(self, summary: &mut api::OrderSummary) {
        use api::{OrderStatus, SubmissionState};
        summary.submission_state = match self {
            Self::Ready | Self::Sending { .. } => SubmissionState::Pending,
            Self::DryRun => SubmissionState::DryRun,
            Self::Accepted { broker_id } => {
                summary.broker_order_id = Some(broker_id.to_string());
                summary.status.get_or_insert(OrderStatus::Accepted);
                SubmissionState::Accepted
            }
            Self::Rejected | Self::Absent => {
                summary.status = Some(OrderStatus::Rejected);
                if matches!(self, Self::Absent) {
                    summary.status_message =
                        Some("No matching order found in repeated broker scans".into());
                }
                SubmissionState::Rejected
            }
            Self::Unknown { .. } => {
                summary.status = Some(OrderStatus::Unknown);
                SubmissionState::Unknown
            }
        };
    }
}

fn cancelable(summary: &api::OrderSummary) -> bool {
    summary.submission_state != api::SubmissionState::DryRun
        && summary.status != Some(api::OrderStatus::PendingCancel)
        && !terminal(summary.status)
}

pub(crate) async fn preview(
    State(host): State<Host>,
    Body(request): Body<api::OrderPreviewRequest>,
) -> Result<Json<api::OrderPreviewResponse>> {
    let ticket = analysis::normalize(request.ticket)?;
    let session = host.session();
    let account = if host.0.live {
        Some(session.account().await?)
    } else {
        None
    };
    let result = analysis::evaluate(
        &session,
        &ticket,
        analysis::Options {
            priced: true,
            date: None,
            iv_multiplier: 1.0,
            span: None,
            table: None,
            chart: false,
        },
    )
    .await?;
    let created_at = now();
    let front = result.front_expiry_at.ok_or_else(Failure::internal)?;
    if front <= created_at {
        return Err(Failure::invalid("The ticket includes an expired option"));
    }
    let order_type = ticket.order_type.into();
    broker_ticket(&ticket.api, ticket.strategy, order_type)?;
    let warnings = preview_warnings(&ticket.api.limit, result.market.as_ref());
    let preview = Preview {
        order_type,
        response: api::OrderPreviewResponse {
            preview_id: Uuid::new_v4().to_string(),
            created_at,
            expires_at: (created_at + PREVIEW_MS).min(front),
            review_expires_at: (created_at + REVIEW_MS).min(front),
            live_orders: host.0.live,
            ticket: ticket.api,
            strategy_type: ticket.strategy,
            net_debit_cents: result.net_debit_cents,
            fees_cents: None,
            buying_power_change_cents: None,
            max_profit: result.max_profit,
            max_loss: result.max_loss,
            estimated: result.estimated,
            warnings,
        },
        session: session.id.clone(),
        account,
    };
    host.0.db.write(|tx| {
        tx.execute(
            "INSERT INTO previews(id, body) VALUES(?1, ?2)",
            params![preview.response.preview_id, json(&preview)?],
        )?;
        Ok(())
    })?;
    tracing::info!(
        name: "order.previewed",
        {
            "griddle.preview.id" = preview.response.preview_id.as_str(),
            "griddle.live_orders" = preview.response.live_orders
        },
        "An order was previewed"
    );
    Ok(Json(preview.response))
}

fn broker_instruction(value: api::Instruction) -> broker::Instruction {
    match value {
        api::Instruction::BuyToOpen => broker::Instruction::BuyToOpen,
        api::Instruction::BuyToClose => broker::Instruction::BuyToClose,
        api::Instruction::SellToOpen => broker::Instruction::SellToOpen,
        api::Instruction::SellToClose => broker::Instruction::SellToClose,
    }
}

fn api_instruction(value: &str) -> Option<api::Instruction> {
    match value {
        "BUY_TO_OPEN" => Some(api::Instruction::BuyToOpen),
        "SELL_TO_OPEN" => Some(api::Instruction::SellToOpen),
        "BUY_TO_CLOSE" => Some(api::Instruction::BuyToClose),
        "SELL_TO_CLOSE" => Some(api::Instruction::SellToClose),
        _ => None,
    }
}

fn broker_duration(value: api::TimeInForce) -> broker::OrderDuration {
    match value {
        api::TimeInForce::Day => broker::OrderDuration::Day,
        api::TimeInForce::Gtc => broker::OrderDuration::GoodTillCancel,
    }
}

fn broker_ticket(
    ticket: &api::OrderTicket,
    strategy: api::StrategyType,
    order_type: OrderType,
) -> Result<broker::OrderRequest> {
    use api::StrategyType;
    use broker::ComplexStrategy;
    let price = ticket.limit.price as f64 / api::PRICE_SCALE as f64;
    if market::price(price) != Some(ticket.limit.price) {
        return Err(Failure::invalid(
            "Price cannot be represented by the broker",
        ));
    }
    Ok(broker::OrderRequest {
        duration: broker_duration(ticket.time_in_force),
        order_type: match order_type {
            OrderType::Limit => broker::OrderType::Limit,
            OrderType::NetDebit => broker::OrderType::NetDebit,
            OrderType::NetCredit => broker::OrderType::NetCredit,
            OrderType::NetZero => broker::OrderType::NetZero,
        },
        complex_order_strategy_type: analysis::strategy_map!(
            strategy,
            StrategyType,
            ComplexStrategy,
            None
        ),
        price,
        order_leg_collection: ticket
            .legs
            .iter()
            .map(|leg| {
                Ok(broker::OrderLeg {
                    quantity: core::order_quantity(leg.quantity, ticket.quantity)
                        .ok_or_else(|| Failure::invalid("Order quantity overflow"))?,
                    instruction: broker_instruction(leg.instruction),
                    instrument: broker::OrderInstrument {
                        symbol: leg.symbol.clone(),
                        asset_type: broker::AssetType::Option,
                    },
                })
            })
            .collect::<Result<_>>()?,
    })
}

fn lifecycle_error(error: core::LifecycleError) -> Failure {
    match error {
        core::LifecycleError::Conflict => {
            Failure::conflict("Idempotency key belongs to another preview")
        }
        core::LifecycleError::AlreadyClaimed => Failure::conflict("Preview already submitted"),
        core::LifecycleError::Expired => Failure(
            StatusCode::GONE,
            api::ErrorCode::PreviewExpired,
            "Preview expired",
        ),
        _ => Failure::internal(),
    }
}

pub(crate) async fn submit(
    State(host): State<Host>,
    Body(input): Body<api::SubmitOrderRequest>,
) -> Result<Json<api::SubmitOrderResponse>> {
    if input.idempotency_key.is_empty()
        || input.idempotency_key.len() > 128
        || !input
            .idempotency_key
            .bytes()
            .all(|byte| byte.is_ascii_graphic())
    {
        return Err(Failure::invalid("Invalid idempotency key"));
    }
    let session = host.session();
    let (summary, send, replayed) = host.0.db.write(|tx| {
        let existing: Option<(String, String, String)> = tx.query_row(
            "SELECT id, preview_id, state FROM order_intents WHERE idempotency_key = ?1",
            [&input.idempotency_key],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).optional()?;
        if let Some((id, preview_id, state)) = existing {
            let state: Persisted = decode(&state)?;
            core::claim_preview(Some((preview_id == input.preview_id, state.into())), true, 0, 0, core::ExecutionMode::DryRun)
                .map_err(lifecycle_error)?;
            return Ok((read_summary(tx, &id)?, None, Some(state.phase())));
        }
        let body: String = tx.query_row("SELECT body FROM previews WHERE id = ?1", [&input.preview_id], |row| row.get(0))
            .optional()?.ok_or_else(|| Failure::missing("Preview not found"))?;
        let preview: Preview = decode(&body)?;
        if preview.session != session.id {
            return Err(Failure::stale("The Schwab token changed. Create a new preview."));
        }
        let already_claimed: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM order_intents WHERE preview_id = ?1)", [&input.preview_id], |row| row.get(0),
        )?;
        let time = now();
        let mode = if preview.response.live_orders { core::ExecutionMode::Live } else { core::ExecutionMode::DryRun };
        let core::Claim::New(mut state) = core::claim_preview(None, already_claimed, preview.response.expires_at, time, mode)
            .map_err(lifecycle_error)? else { return Err(Failure::internal()); };
        if mode == core::ExecutionMode::Live && !host.0.live {
            return Err(Failure::stale("The host is in dry-run mode. Create a new preview."));
        }
        if analysis::normalize(preview.response.ticket.clone())?.api != preview.response.ticket {
            return Err(Failure::stale("Order units changed. Create a new preview."));
        }
        let send = if mode == core::ExecutionMode::Live {
            let account = preview.account.as_ref().ok_or_else(Failure::internal)?;
            state = core::begin_send(state, time).map_err(lifecycle_error)?;
            Some((account.clone(), broker_ticket(&preview.response.ticket, preview.response.strategy_type, preview.order_type)?))
        } else { None };
        let state = Persisted::from(state);
        let id = Uuid::new_v4().to_string();
        let mut summary = api::OrderSummary {
            order_id: id.clone(), ticket: preview.response.ticket, entered_at: Some(time),
            strategy_type: Some(preview.response.strategy_type), broker_order_id: None,
            submission_state: api::SubmissionState::Pending, status: None,
            raw_status: None, status_message: None, filled_quantity: None, remaining_quantity: None,
            midpoint: None, average_fill_price: None, fills: Vec::new(), cancelable: false,
        };
        state.apply(&mut summary);
        tx.execute("INSERT INTO order_intents(id, preview_id, idempotency_key, phase, state, account) VALUES(?1,?2,?3,?4,?5,?6)",
            params![id, input.preview_id, input.idempotency_key, state.phase(), json(&state)?, preview.account])?;
        save_summary(tx, &summary)?;
        Ok((summary, send, None))
    })?;
    if let Some(phase) = replayed {
        tracing::info!(
            name: "order.replayed",
            {
                "griddle.order.id" = summary.order_id.as_str(),
                "griddle.order.phase" = phase
            },
            "A submission was repeated; nothing was sent again"
        );
    } else {
        tracing::info!(
            name: "order.submitted",
            {
                "griddle.order.id" = summary.order_id.as_str(),
                "griddle.preview.id" = input.preview_id.as_str()
            },
            "An order was submitted"
        );
    }
    let order = if let Some((account, wire)) = send {
        let id = summary.order_id.clone();
        let span = tracing::info_span!(
            "order.send",
            "griddle.order.id" = id.as_str(),
            "otel.status_code" = Empty,
        );
        let task = async move {
            tracing::info!(
                name: "order.send_started",
                { "griddle.order.id" = id.as_str() },
                "Sending an order to Schwab"
            );
            host.send(&session, &id, &account, &wire).await
        };
        let task = tokio::spawn(task.instrument(span));
        task.await.map_err(|_| Failure::internal())??
    } else {
        summary
    };
    Ok(Json(api::SubmitOrderResponse { order }))
}

fn read_summary(db: &Connection, id: &str) -> Result<api::OrderSummary> {
    let body: String = db
        .query_row("SELECT body FROM order_history WHERE id=?1", [id], |row| {
            row.get(0)
        })
        .optional()?
        .ok_or_else(|| Failure::missing("Order not found"))?;
    let mut summary: api::OrderSummary = decode(&body)?;
    let mut query = db.prepare("SELECT body FROM fills WHERE order_id=?1 ORDER BY sequence")?;
    for body in query.query_map([id], |row| row.get::<_, String>(0))? {
        summary.fills.push(decode(&body?)?);
    }
    summary.cancelable = cancelable(&summary);
    Ok(summary)
}

fn terminal(status: Option<api::OrderStatus>) -> bool {
    use api::OrderStatus::*;
    matches!(
        status,
        Some(Filled | Canceled | Rejected | Expired | Replaced)
    )
}

fn save_summary(db: &Connection, summary: &api::OrderSummary) -> Result<()> {
    let mut body = summary.clone();
    body.fills.clear();
    let closed =
        terminal(summary.status) || summary.submission_state == api::SubmissionState::DryRun;
    db.execute(
        "INSERT INTO order_history(id, entered_at, terminal, body) VALUES(?1,?2,?3,?4)
         ON CONFLICT(id) DO UPDATE SET entered_at=excluded.entered_at, terminal=excluded.terminal, body=excluded.body",
        params![summary.order_id, summary.entered_at.unwrap_or(0), closed, json(&body)?],
    )?;
    if !summary.fills.is_empty() {
        db.execute("DELETE FROM fills WHERE order_id=?1", [&summary.order_id])?;
        for (index, fill) in summary.fills.iter().enumerate() {
            db.execute(
                "INSERT INTO fills(order_id, sequence, body) VALUES(?1,?2,?3)",
                params![summary.order_id, index, json(fill)?],
            )?;
        }
    }
    Ok(())
}

fn intent_state(db: &Connection, id: &str) -> Result<Persisted> {
    let body: String =
        db.query_row("SELECT state FROM order_intents WHERE id=?1", [id], |row| {
            row.get(0)
        })?;
    decode(&body)
}

fn save_state(db: &Connection, summary: &mut api::OrderSummary, state: Persisted) -> Result<()> {
    state.apply(summary);
    db.execute(
        "UPDATE order_intents SET phase=?2, state=?3 WHERE id=?1",
        params![summary.order_id, state.phase(), json(&state)?],
    )?;
    save_summary(db, summary)
}

fn link(db: &Connection, local: &str, account: &str, broker_id: i64) -> Result<bool> {
    Ok(db.execute(
        "INSERT OR IGNORE INTO broker_links(account,broker_id,order_id) VALUES(?1,?2,?3)",
        params![account, broker_id, local],
    )? == 1)
}

impl Host {
    async fn send(
        &self,
        session: &Session,
        id: &str,
        account: &str,
        order: &broker::OrderRequest,
    ) -> Result<api::OrderSummary> {
        let (outcome, message) = match session.broker.place_order(account, order).await {
            Ok(broker::PlaceOutcome::Accepted { id }) if id > 0 => {
                (core::SendOutcome::Accepted(id), None)
            }
            Ok(broker::PlaceOutcome::Rejected { status, message }) => (
                core::SendOutcome::Rejected,
                message.or_else(|| Some(format!("Schwab rejected the order (HTTP {status})"))),
            ),
            Err(
                error @ (broker::Error::AuthorizationRequired
                | broker::Error::RefreshRejected
                | broker::Error::InvalidInput(_)
                | broker::Error::RateLimited),
            ) => (core::SendOutcome::Rejected, Some(error.to_string())),
            _ => (core::SendOutcome::Unknown, None),
        };
        let (summary, phase) = self.0.db.write(|tx| {
            let state = intent_state(tx, id)?;
            let mut summary = read_summary(tx, id)?;
            summary.status_message = message;
            let outcome = match outcome {
                core::SendOutcome::Accepted(broker_id) if !link(tx, id, account, broker_id)? => {
                    core::SendOutcome::Unknown
                }
                _ => outcome,
            };
            let next: Persisted = core::record_outcome(state.into(), outcome)
                .map_err(lifecycle_error)?
                .into();
            save_state(tx, &mut summary, next)?;
            Ok((summary, next.phase()))
        })?;
        macro_rules! finished {
            ($level:ident) => {
                tracing::$level!(
                    name: "order.send_finished",
                    { "griddle.order.id" = id, "griddle.order.phase" = phase },
                    "An order send finished"
                )
            };
        }
        match phase {
            "rejected" => finished!(warn),
            "unknown" => {
                // So that a search for traces with errors finds it.
                Span::current().record("otel.status_code", "ERROR");
                finished!(error);
            }
            _ => finished!(info),
        }
        Ok(summary)
    }

    /// One run of the order tracking job.
    pub(crate) async fn track_orders(&self, log: &Log) -> Report {
        self.refresh_orders(log).await.unwrap_or_else(|failure| {
            log.error(failure.2);
            Report::failed(failure.2)
        })
    }

    /// Reconciles unknown sends and reads open orders, unless that was just
    /// done. `log` hears what it did.
    pub(crate) async fn refresh_orders(&self, log: &Log) -> Result<Report> {
        let Ok(mut tracking) = self.0.tracking.try_lock() else {
            return Ok(Report::done_elsewhere("Another order read is in progress"));
        };
        if tracking
            .last_refresh
            .is_some_and(|time| time.elapsed() < TRACKING_INTERVAL)
        {
            return Ok(Report::done_elsewhere(
                "Orders were read less than 15 s ago",
            ));
        }
        let session = self.session();
        let unknown = self.0.db.read(read_unknown)?;
        if !unknown.is_empty() {
            tracking.last_refresh = Some(tokio::time::Instant::now());
        }
        let sends: usize = unknown.values().map(Vec::len).sum();
        if sends > 0 {
            log.note(format!("Reconciling sends with unknown outcome: {sends}"));
        }
        let mut failures = Failures {
            log: log.clone(),
            reasons: BTreeMap::new(),
            sign_in: false,
        };
        let mut reconciled = 0;
        for (account, intents) in unknown {
            reconciled += self
                .reconcile_account(&session, &account, &intents, log, &mut failures)
                .await?;
        }
        if sends > 0 {
            log.note(format!("Reconciled {reconciled} of {sends} unknown sends"));
        }
        let linked = self.0.db.read(|db| {
            let mut query = db.prepare(
                "SELECT broker_links.order_id,account,broker_id FROM broker_links
                 JOIN order_history ON broker_links.order_id=order_history.id WHERE terminal=0
                 ORDER BY broker_links.order_id",
            )?;
            Ok(query
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?)
        })?;
        if !linked.is_empty() {
            tracking.last_refresh = Some(tokio::time::Instant::now());
        }
        let start = tracking.last_link.as_ref().map_or(0, |last| {
            linked.partition_point(|(local, _, _)| local <= last)
        });
        let mut read = 0;
        for (local, account, broker_id) in linked[start..]
            .iter()
            .chain(&linked[..start])
            .take(LINKED_READS_PER_REFRESH)
        {
            tracking.last_link = Some(local.clone());
            match session.broker.get_order(account, *broker_id).await {
                Ok(order) => {
                    let changed = self.0.db.write(|tx| observe(tx, local, &order))?;
                    status_changed(local, changed);
                    read += 1;
                }
                Err(error @ broker::Error::AuthorizationRequired) => {
                    failures.add(&error);
                    break;
                }
                Err(error) => failures.add(&error),
            }
        }
        let open = linked.len();
        if open > 0 {
            log.note(format!("Checked {read} of {open} open orders"));
        }
        Ok(if failures.sign_in {
            Report::failed(SIGN_IN_NEEDED)
        } else if failures.count() > 0 {
            Report::failed(format!("Failed order reads: {}", failures.count()))
        } else if sends > 0 {
            Report::succeeded(format!(
                "Reconciled {reconciled} of {sends} unknown sends, checked {read} open orders"
            ))
        } else if open > 0 {
            Report::succeeded(format!("Checked {read} of {open} open orders"))
        } else {
            Report::skipped("No unknown sends or open orders")
        })
    }

    /// Returns how many of `intents` have a known outcome now.
    async fn reconcile_account(
        &self,
        session: &Session,
        account: &str,
        intents: &[Unknown],
        log: &Log,
        failures: &mut Failures,
    ) -> Result<usize> {
        let earliest = intents
            .iter()
            .map(|intent| intent.attempted_at)
            .min()
            .ok_or_else(Failure::internal)?;
        let scanned_at = now();
        let start = DateTime::<Utc>::from_timestamp_millis(scan_start(earliest))
            .ok_or_else(Failure::internal)?;
        let end =
            DateTime::<Utc>::from_timestamp_millis(scanned_at.saturating_add(SCAN_CLOCK_SKEW_MS))
                .ok_or_else(Failure::internal)?;
        let query = broker::OrderQuery {
            from_entered_time: start,
            to_entered_time: end,
            max_results: Some(HISTORY_CAP),
            status: None,
        };
        let (orders, covers_future) = match session.broker.list_orders(account, query.clone()).await
        {
            Ok(orders) => (Some(orders), true),
            Err(broker::Error::Http { status: 400, .. }) => {
                let retry = broker::OrderQuery {
                    to_entered_time: Utc::now(),
                    ..query
                };
                let retried = session.broker.list_orders(account, retry).await;
                if let Err(error) = &retried {
                    failures.add(error);
                }
                (retried.ok(), false)
            }
            Err(error) => {
                failures.add(&error);
                (None, false)
            }
        };
        let mut flat = Vec::new();
        if let Some(orders) = &orders {
            let mut pending: Vec<_> = orders.iter().collect();
            while let Some(order) = pending.pop() {
                flat.push(order);
                if let Some(children) = &order.child_order_strategies {
                    pending.extend(children);
                }
            }
        }
        let ids: BTreeSet<_> = flat.iter().map(|order| order.order_id).collect();
        let complete = orders
            .as_ref()
            .is_some_and(|orders| orders.len() < HISTORY_CAP as usize)
            && flat.len() < HISTORY_CAP as usize
            && ids.len() == flat.len()
            && ids.iter().all(|id| *id > 0);
        if orders.is_some() && !complete {
            log.error("Schwab's order list was incomplete, so no send was ruled out");
        }
        let (reconciled, resolved, changed) = self.0.db.write(|tx| {
            let active: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM order_intents WHERE account=?1 AND phase='sending')",
                [account],
                |row| row.get(0),
            )?;
            let current_count: usize = tx.query_row(
                "SELECT count(*) FROM order_intents WHERE account=?1 AND phase='unknown'",
                [account],
                |row| row.get(0),
            )?;
            if active || current_count != intents.len() {
                log.note("Reconciliation waits while orders are being sent");
                return Ok((0, Vec::new(), Vec::new()));
            }
            let mut linked = tx.prepare("SELECT broker_id FROM broker_links WHERE account=?1")?;
            let linked = linked
                .query_map([account], |row| row.get::<_, i64>(0))?
                .collect::<rusqlite::Result<BTreeSet<_>>>()?;
            let candidates: Vec<Vec<_>> = intents
                .iter()
                .map(|intent| {
                    flat.iter()
                        .copied()
                        .filter(|order| !linked.contains(&order.order_id))
                        .map(|order| (order, match_order(intent, order)))
                        .filter(|(_, matching)| *matching != Match::No)
                        .collect()
                })
                .collect();
            let mut reconciled = 0;
            let (mut resolved, mut changed) = (Vec::new(), Vec::new());
            for (intent, matches) in intents.iter().zip(&candidates) {
                let state = intent_state(tx, &intent.id)?;
                let Persisted::Unknown {
                    attempted_at,
                    first_absence,
                } = state
                else {
                    continue;
                };
                let mut summary = read_summary(tx, &intent.id)?;
                let mut matched = None;
                let evidence = if complete {
                    let mut adoption = matches
                        .iter()
                        .filter(|(_, matching)| matching.is_adoption_candidate());
                    match (adoption.next(), adoption.next()) {
                        (None, None)
                            if covers_future
                                && matches.is_empty()
                                && scanned_at >= attempted_at
                                && first_absence.is_none_or(|first| scanned_at >= first) =>
                        {
                            core::Reconciliation::CompleteNoMatch { scanned_at }
                        }
                        (Some((order, Match::Exact)), None)
                            if candidates
                                .iter()
                                .flatten()
                                .filter(|(other, matching)| {
                                    matching.is_adoption_candidate()
                                        && other.order_id == order.order_id
                                })
                                .count()
                                == 1
                                && link(tx, &intent.id, account, order.order_id)? =>
                        {
                            matched = Some(*order);
                            core::Reconciliation::UniqueMatch(order.order_id)
                        }
                        _ => core::Reconciliation::Inconclusive,
                    }
                } else {
                    core::Reconciliation::Inconclusive
                };
                let next = core::reconcile(state.into(), evidence).map_err(lifecycle_error)?;
                if !matches!(next, core::Submission::Unknown { .. }) {
                    reconciled += 1;
                    resolved.push((intent.id.clone(), Persisted::from(next).phase()));
                }
                save_state(tx, &mut summary, next.into())?;
                if let Some(order) = matched {
                    changed.push((intent.id.clone(), observe(tx, &intent.id, order)?));
                }
            }
            Ok((reconciled, resolved, changed))
        })?;
        for (id, phase) in resolved {
            tracing::info!(
                name: "order.reconciled",
                { "griddle.order.id" = id.as_str(), "griddle.order.phase" = phase },
                "An order's unknown outcome was settled"
            );
        }
        for (id, status) in changed {
            status_changed(&id, status);
        }
        Ok(reconciled)
    }
}

pub(crate) fn recover_sends(db: &crate::storage::Store) -> Result<()> {
    let recovered = db.write(|tx| {
        let mut query = tx.prepare("SELECT id,state FROM order_intents WHERE phase='sending'")?;
        let interrupted = query
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut recovered = Vec::new();
        for (id, state) in interrupted {
            let state: Persisted = decode(&state)?;
            let next = core::record_outcome(state.into(), core::SendOutcome::Unknown)
                .map_err(lifecycle_error)?;
            let mut summary = read_summary(tx, &id)?;
            save_state(tx, &mut summary, next.into())?;
            recovered.push(id);
        }
        let canceling = tx
            .prepare("SELECT id FROM order_intents WHERE cancel_state='sending'")?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        tx.execute(
            "UPDATE order_intents SET cancel_state='unknown' WHERE cancel_state='sending'",
            [],
        )?;
        Ok((recovered, canceling))
    })?;
    let (sends, cancellations) = recovered;
    for id in cancellations {
        tracing::warn!(
            name: "order.cancel_recovered_unknown",
            { "griddle.order.id" = id.as_str() },
            "A cancellation was interrupted; its outcome is unknown"
        );
    }
    for id in sends {
        tracing::warn!(
            name: "order.recovered_unknown",
            { "griddle.order.id" = id.as_str() },
            "A send was interrupted; its outcome is unknown"
        );
    }
    Ok(())
}

struct Unknown {
    id: String,
    attempted_at: i64,
    preview: Preview,
}

fn read_unknown(db: &Connection) -> Result<BTreeMap<String, Vec<Unknown>>> {
    let mut query = db.prepare(
        "SELECT order_intents.id, account, state, body FROM order_intents
         JOIN previews ON preview_id=previews.id WHERE phase='unknown'",
    )?;
    let mut unknown = BTreeMap::<_, Vec<_>>::new();
    for row in query.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
        ))
    })? {
        let (id, account, state, preview) = row?;
        let Persisted::Unknown { attempted_at, .. } = decode(&state)? else {
            return Err(Failure::internal());
        };
        unknown.entry(account).or_default().push(Unknown {
            id,
            attempted_at,
            preview: decode(&preview)?,
        });
    }
    Ok(unknown)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Match {
    No,
    AbsenceOnly,
    Possible,
    Exact,
}

impl Match {
    fn is_adoption_candidate(self) -> bool {
        matches!(self, Self::Possible | Self::Exact)
    }
}

fn attempt_second(attempted_at: i64) -> i64 {
    attempted_at.saturating_sub(attempted_at.rem_euclid(1_000))
}

fn scan_start(attempted_at: i64) -> i64 {
    attempt_second(attempted_at).saturating_sub(SCAN_CLOCK_SKEW_MS)
}

fn match_order(intent: &Unknown, order: &broker::Order) -> Match {
    let entered = order.entered_time.map(|time| time.timestamp_millis());
    let adoption_start = attempt_second(intent.attempted_at).saturating_sub(ADOPTION_LOOKBACK_MS);
    if entered.is_some_and(|time| time < scan_start(intent.attempted_at)) {
        return Match::No;
    }
    let expected = &intent.preview.response.ticket;
    let expected_type = match intent.preview.order_type {
        OrderType::Limit => "LIMIT",
        OrderType::NetDebit => "NET_DEBIT",
        OrderType::NetCredit => "NET_CREDIT",
        OrderType::NetZero => "NET_ZERO",
    };
    let price = order.price.and_then(market::price);
    let duration = order.duration.as_deref();
    let expected_duration = broker_duration(expected.time_in_force).as_str();
    if order
        .order_type
        .as_deref()
        .is_some_and(|kind| kind != expected_type)
        || price.is_some_and(|price| price != expected.limit.price)
        || duration.is_some_and(|duration| duration != expected_duration)
    {
        return Match::No;
    }
    let possible = if entered.is_some_and(|time| time < adoption_start) {
        Match::AbsenceOnly
    } else {
        Match::Possible
    };
    let Some(legs) = &order.order_leg_collection else {
        return possible;
    };
    if legs.len() != expected.legs.len() {
        return Match::No;
    }
    let actual = legs
        .iter()
        .map(|leg| {
            let instrument = leg.instrument.as_ref()?;
            if instrument
                .asset_type
                .as_deref()
                .is_some_and(|kind| kind != "OPTION")
            {
                return None;
            }
            Some((
                market::osi(instrument.symbol.as_deref()?).ok()?.0,
                api_instruction(leg.instruction.as_deref()?)? as u8,
                market::whole_u32(leg.quantity?)?,
            ))
        })
        .collect::<Option<Vec<_>>>();
    let Some(mut actual) = actual else {
        return possible;
    };
    let wanted = intent
        .preview
        .response
        .ticket
        .legs
        .iter()
        .map(|leg| {
            Some((
                leg.symbol.clone(),
                leg.instruction as u8,
                core::order_quantity(leg.quantity, intent.preview.response.ticket.quantity)?,
            ))
        })
        .collect::<Option<Vec<_>>>();
    let Some(mut wanted) = wanted else {
        return possible;
    };
    actual.sort_unstable();
    wanted.sort_unstable();
    if actual != wanted {
        return Match::No;
    }
    if possible == Match::AbsenceOnly
        || entered.is_none()
        || order.order_type.is_none()
        || price.is_none()
        || duration.is_none()
    {
        possible
    } else {
        Match::Exact
    }
}

fn status(order: &broker::Order) -> api::OrderStatus {
    use api::OrderStatus::*;
    match order.status.as_str() {
        "NEW" => New,
        "ACCEPTED" => Accepted,
        "QUEUED" => Queued,
        "WORKING" => Working,
        "PENDING_CANCEL" => PendingCancel,
        "PARTIALLY_FILLED" => PartiallyFilled,
        "FILLED" => Filled,
        "CANCELED" | "CANCELLED" => Canceled,
        "REJECTED" => Rejected,
        "EXPIRED" => Expired,
        "REPLACED" => Replaced,
        _ if order.state() == broker::OrderState::Pending => Pending,
        _ => Unknown,
    }
}

/// Records an order's new status once its change is committed.
fn status_changed(id: &str, status: Option<api::OrderStatus>) {
    let Some(status) = status else {
        return;
    };
    tracing::info!(
        name: "order.status_changed",
        { "griddle.order.id" = id, "griddle.order.status" = word(status) },
        "An order's status changed"
    );
}

/// The name a fixed value has on the wire.
fn word(value: impl Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Returns the order's status if this changed it.
fn observe(
    db: &Connection,
    local: &str,
    order: &broker::Order,
) -> Result<Option<api::OrderStatus>> {
    let mut summary = read_summary(db, local)?;
    let previous_status = summary.status;
    let observed = status(order);
    if !terminal(summary.status) || summary.status == Some(observed) {
        if summary.status != Some(observed) || order.status_description.is_some() {
            summary.status_message.clone_from(&order.status_description);
        }
        summary.status = Some(observed);
        summary.raw_status = Some(order.status.clone());
    }
    summary.entered_at = order
        .entered_time
        .map(|time| time.timestamp_millis())
        .or(summary.entered_at);
    if let Some(filled) = filled_units(order, &summary.ticket, order.filled_quantity) {
        summary.filled_quantity = Some(
            summary
                .filled_quantity
                .map_or(filled, |old| old.max(filled)),
        );
    }
    if let Some(remaining) = filled_units(order, &summary.ticket, order.remaining_quantity) {
        summary.remaining_quantity = Some(
            summary
                .remaining_quantity
                .map_or(remaining, |old| old.min(remaining)),
        );
    }
    let mut observed_fills = Vec::new();
    for activity in order
        .order_activity_collection
        .iter()
        .flatten()
        .filter(|activity| activity.execution_type.as_deref() == Some("FILL"))
    {
        for (index, fill) in activity.execution_legs.iter().flatten().enumerate() {
            let leg = order
                .order_leg_collection
                .iter()
                .flatten()
                .find(|leg| leg.leg_id.is_some() && leg.leg_id == fill.leg_id);
            let symbol = leg
                .and_then(|leg| leg.instrument.as_ref()?.symbol.as_ref())
                .and_then(|symbol| market::osi(symbol).ok().map(|(symbol, _)| symbol));
            observed_fills.push(api::OrderFill {
                fill_id: activity
                    .activity_id
                    .as_ref()
                    .filter(|id| id.is_number() || id.is_string())
                    .map(|id| format!("{id}:{index}")),
                symbol,
                instruction: leg.and_then(|leg| api_instruction(leg.instruction.as_deref()?)),
                quantity: fill.quantity.and_then(market::whole_u32),
                price: fill.price.and_then(market::price),
                filled_at: fill.time.map(|time| time.timestamp_millis()),
            });
        }
    }
    let mut previous = summary.fills.clone();
    for fill in observed_fills {
        if let Some(index) = previous.iter().position(|existing| match &fill.fill_id {
            Some(id) => existing.fill_id.as_ref() == Some(id),
            None => existing == &fill,
        }) {
            previous.swap_remove(index);
            if let Some(id) = &fill.fill_id
                && let Some(existing) = summary
                    .fills
                    .iter_mut()
                    .find(|existing| existing.fill_id.as_ref() == Some(id))
            {
                existing.symbol = fill.symbol.or(existing.symbol.take());
                existing.instruction = fill.instruction.or(existing.instruction);
                existing.quantity = fill.quantity.or(existing.quantity);
                existing.price = fill.price.or(existing.price);
                existing.filled_at = fill.filled_at.or(existing.filled_at);
            }
        } else {
            summary.fills.push(fill);
        }
    }
    if let Some((fills, units)) = matched_price_fills(&summary) {
        summary.average_fill_price = core::average_fill_price(&fills, units)
            .ok()
            .or(summary.average_fill_price);
    }
    if terminal(summary.status) {
        db.execute(
            "UPDATE order_intents SET cancel_state=?2 WHERE id=?1 AND cancel_state IS NOT NULL",
            params![
                local,
                if summary.status == Some(api::OrderStatus::Canceled) {
                    "confirmed"
                } else {
                    "rejected"
                }
            ],
        )?;
    }
    save_summary(db, &summary)?;
    Ok(summary
        .status
        .filter(|status| Some(*status) != previous_status))
}

fn filled_units(
    order: &broker::Order,
    ticket: &api::OrderTicket,
    quantity: Option<f64>,
) -> Option<u32> {
    let quantity = market::whole_u32(quantity?)?;
    // When the broker supplies an order-level total, scale its fill counters
    // to the ticket's package units. Only whole packages count as filled.
    let units = match order.quantity {
        Some(total) => {
            let total =
                market::whole_u32(total).filter(|total| *total > 0 && quantity <= *total)?;
            let packages = ticket.quantity;
            if packages == 0 || !total.is_multiple_of(packages) {
                return None;
            }
            let scale = total / packages;
            let contracts: u64 = ticket.legs.iter().map(|leg| u64::from(leg.quantity)).sum();
            if scale != 1
                && u64::from(scale) != contracts
                && !ticket.legs.iter().any(|leg| leg.quantity == scale)
            {
                return None;
            }
            if !quantity.is_multiple_of(scale) {
                return None;
            }
            quantity / scale
        }
        None => quantity,
    };
    (units <= ticket.quantity).then_some(units)
}

fn matched_price_fills(summary: &api::OrderSummary) -> Option<(Vec<core::PriceFill>, u32)> {
    let units = summary.filled_quantity.filter(|units| *units > 0)?;
    let mut fills = Vec::with_capacity(summary.fills.len());
    let mut counts = BTreeMap::<&str, u64>::new();
    for fill in &summary.fills {
        let symbol = fill.symbol.as_deref()?;
        let quantity = fill.quantity.filter(|quantity| *quantity > 0)?;
        let leg = summary
            .ticket
            .legs
            .iter()
            .find(|leg| leg.symbol == symbol)?;
        if fill.instruction != Some(leg.instruction) {
            return None;
        }
        let count = counts.entry(symbol).or_default();
        *count = count.checked_add(u64::from(quantity))?;
        fills.push(core::PriceFill {
            price: fill.price?,
            quantity,
            side: analysis::leg_side(leg.instruction),
        });
    }
    if summary.ticket.legs.iter().any(|leg| {
        core::order_quantity(leg.quantity, units).is_none_or(|expected| {
            counts.get(leg.symbol.as_str()).copied() != Some(u64::from(expected))
        })
    }) {
        return None;
    }
    Some((fills, units))
}

/// Reads orders for a request, waiting 2 s at most. A read that was not left to
/// another also comes back as an entry for order tracking's history.
async fn refresh_for_poll(host: &Host) -> (Option<api::JobRun>, Result<()>) {
    const CUT_OFF: &str = "The order read took over 2 s and was cut off";
    let attempt = Attempt::start();
    let done =
        tokio::time::timeout(Duration::from_secs(2), host.refresh_orders(&attempt.log)).await;
    let (report, read) = match done {
        Ok(Ok(report)) => (report, Ok(())),
        Ok(Err(failure)) => {
            attempt.log.error(failure.2);
            (Report::failed(failure.2), Err(failure))
        }
        Err(_) => {
            attempt.log.error(CUT_OFF);
            (Report::failed(CUT_OFF), Ok(()))
        }
    };
    let run =
        (!report.was_done_elsewhere()).then(|| attempt.entry(api::JobTrigger::OnDemand, report));
    (run, read)
}

/// Answers with what `list` finds after an order read.
async fn after_refresh<T>(host: &Host, list: impl FnOnce() -> Result<T>) -> Result<T> {
    let (run, read) = refresh_for_poll(host).await;
    let listed = read.and_then(|()| list());
    // Recorded last, so that the write cannot get ahead of the listing.
    if let Some(run) = run {
        host.record_on_demand(run);
    }
    listed
}

pub(crate) async fn open(State(host): State<Host>) -> Result<Json<api::OpenOrdersResponse>> {
    let orders = after_refresh(&host, || list(&host, true, None, None, HISTORY_CAP)).await?;
    Ok(Json(api::OpenOrdersResponse { orders }))
}

pub(crate) async fn history(
    State(host): State<Host>,
    Params(query): Params<api::OrderHistoryRequest>,
) -> Result<Json<api::OrderHistoryResponse>> {
    let limit = query.limit.unwrap_or(100);
    if !(1..=HISTORY_CAP).contains(&limit)
        || query
            .from_entered_at
            .zip(query.to_entered_at)
            .is_some_and(|(from, to)| from > to)
    {
        return Err(Failure::invalid("Invalid history range or limit"));
    }
    let orders = after_refresh(&host, || {
        list(
            &host,
            false,
            query.from_entered_at,
            query.to_entered_at,
            limit,
        )
    })
    .await?;
    Ok(Json(api::OrderHistoryResponse { orders }))
}

fn list(
    host: &Host,
    open: bool,
    from: Option<i64>,
    to: Option<i64>,
    limit: u32,
) -> Result<Vec<api::OrderSummary>> {
    host.0.db.read(|db| {
        let mut query = db.prepare(
            "SELECT id FROM order_history WHERE (?1=0 OR terminal=0)
             AND (?2 IS NULL OR entered_at>=?2) AND (?3 IS NULL OR entered_at<=?3)
             ORDER BY entered_at DESC,id LIMIT ?4",
        )?;
        query
            .query_map(params![open, from, to, limit], |row| {
                row.get::<_, String>(0)
            })?
            .map(|id| read_summary(db, &id?))
            .collect()
    })
}

fn observed_cancellation(
    status: Option<api::OrderStatus>,
    fallback: api::CancellationState,
) -> api::CancellationState {
    use api::{CancellationState as C, OrderStatus};
    match status {
        Some(OrderStatus::Canceled) => C::Confirmed,
        Some(OrderStatus::PendingCancel) => C::Pending,
        _ if terminal(status) => C::Rejected,
        _ => fallback,
    }
}

pub(crate) async fn cancel(
    State(host): State<Host>,
    Body(request): Body<api::CancelOrderRequest>,
) -> Result<Json<api::CancelOrderResponse>> {
    use api::CancellationState as C;
    let local = request.order_id;
    let session = host.session();
    let (order, stored, target) = host.0.db.write(|tx| {
        let order = read_summary(tx, &local)?;
        let stored: Option<String> = tx.query_row(
            "SELECT cancel_state FROM order_intents WHERE id=?1",
            [&local],
            |row| row.get(0),
        )?;
        let state = match stored.as_deref() {
            _ if order.status == Some(api::OrderStatus::Canceled) => C::Confirmed,
            _ if terminal(order.status)
                || order.submission_state == api::SubmissionState::DryRun =>
            {
                C::Rejected
            }
            _ if order.status == Some(api::OrderStatus::PendingCancel) => C::Pending,
            Some("sending" | "pending") => C::Pending,
            Some("rejected") => C::Rejected,
            _ => C::Unknown,
        };
        if stored.as_deref() == Some("sending")
            || order.status == Some(api::OrderStatus::PendingCancel)
            || terminal(order.status)
            || order.submission_state == api::SubmissionState::DryRun
        {
            return Ok((order, state, None));
        }
        if !host.0.live {
            return Err(Failure::conflict("The host is in dry-run mode"));
        }
        let target: Option<(String, i64)> = tx
            .query_row(
                "SELECT account,broker_id FROM broker_links WHERE order_id=?1",
                [&local],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if target.is_some() {
            tx.execute(
                "UPDATE order_intents SET cancel_state='sending' WHERE id=?1",
                [&local],
            )?;
        }
        Ok((order, state, target))
    })?;
    let response = if let Some((account, id)) = target {
        let span = tracing::info_span!(
            "order.cancel",
            "griddle.order.id" = local.as_str(),
            "otel.status_code" = Empty,
        );
        let order_id = local.clone();
        let task = async move {
            let (state, observed, message) = match session.broker.cancel_order(&account, id).await {
                Ok(broker::CancelOutcome::Acknowledged { order }) => (C::Pending, order, None),
                Ok(broker::CancelOutcome::Rejected { status, message }) => (
                    C::Rejected,
                    None,
                    message.or_else(|| {
                        Some(format!("Schwab rejected the cancellation (HTTP {status})"))
                    }),
                ),
                _ => (C::Unknown, None, None),
            };
            let (response, changed) = host.0.db.write(|tx| {
                let mut changed = None;
                if let Some(observed) = observed.as_deref() {
                    changed = observe(tx, &local, observed)?;
                }
                let mut order = read_summary(tx, &local)?;
                let state = observed_cancellation(order.status, state);
                if state == C::Rejected
                    && !terminal(order.status)
                    && let Some(message) = message
                {
                    order.status_message = Some(message);
                    save_summary(tx, &order)?;
                }
                let text = match state {
                    C::Pending => "pending",
                    C::Confirmed => "confirmed",
                    C::Rejected => "rejected",
                    C::Unknown => "unknown",
                };
                tx.execute(
                    "UPDATE order_intents SET cancel_state=?2 WHERE id=?1",
                    params![local, text],
                )?;
                let response = api::CancelOrderResponse {
                    cancellation_state: state,
                    order,
                };
                Ok((response, changed))
            })?;
            status_changed(&local, changed);
            if state != C::Rejected || terminal(response.order.status) {
                return Ok(response);
            }

            // The rejected attempt is durable. A retry can send while this read is in flight.
            let observed = session.broker.get_order(&account, id).await.ok();
            let (response, changed) = host.0.db.write(|tx| {
                let mut order = read_summary(tx, &local)?;
                let mut changed = None;
                if let Some(observed) = &observed {
                    let reported = Some(status(observed));
                    // A delayed read can predate a retry that has since reached PendingCancel.
                    if order.status != Some(api::OrderStatus::PendingCancel)
                        || reported == order.status
                        || terminal(reported)
                    {
                        changed = observe(tx, &local, observed)?;
                        order = read_summary(tx, &local)?;
                    }
                }
                let response = api::CancelOrderResponse {
                    cancellation_state: observed_cancellation(order.status, C::Rejected),
                    order,
                };
                Ok((response, changed))
            })?;
            status_changed(&local, changed);
            Ok::<_, Failure>(response)
        };
        let task = async move {
            let response = task.await?;
            let state = response.cancellation_state;
            macro_rules! finished {
                ($level:ident) => {
                    tracing::$level!(
                        name: "order.cancel_finished",
                        {
                            "griddle.order.id" = order_id.as_str(),
                            "griddle.cancel.state" = word(state)
                        },
                        "A cancellation finished"
                    )
                };
            }
            match state {
                C::Rejected => finished!(warn),
                C::Unknown => {
                    Span::current().record("otel.status_code", "ERROR");
                    finished!(error);
                }
                _ => finished!(info),
            }
            Ok::<_, Failure>(response)
        };
        tokio::spawn(task.instrument(span))
            .await
            .map_err(|_| Failure::internal())??
    } else {
        api::CancelOrderResponse {
            cancellation_state: stored,
            order,
        }
    };
    Ok(Json(response))
}
