//! Durable three-minute observations of confirmed option holdings.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use axum::{Json, extract::State};
use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::America::New_York;
use griddle_api as api;
use griddle_schwab as broker;
use rusqlite::{OptionalExtension, params};

use crate::{
    Failure, Host, Params, Result,
    jobs::{Log, Report},
    market::{self, OptionSession},
    session::Session,
    storage::{Store, decode, json},
    trades,
};

pub(crate) const KIND: &str = "positionPriceCapture";
pub(crate) const NAME: &str = "Position price capture";
pub(crate) const SECONDS: u32 = 180;
const PRICE_BUDGET: Duration = Duration::from_secs(8);
const HOURS_BUDGET: Duration = Duration::from_secs(5);
const QUOTE_BATCH: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Holding {
    symbol: String,
    quantity: i64,
    open_at: i64,
    close_at: i64,
}

fn on_date(session: &broker::MarketSession, date: NaiveDate) -> bool {
    session.start < session.end
        && session.start.with_timezone(&New_York).date_naive() == date
        && session.end.with_timezone(&New_York).date_naive() == date
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Block {
    Connection,
    Inventory(usize),
    Closed,
    Hours,
    Storage,
    Replaced,
}

impl Block {
    pub fn need(self) -> Option<api::JobNeed> {
        match self {
            Self::Connection => Some(api::JobNeed::Connection),
            Self::Closed => Some(api::JobNeed::MarketClosed),
            Self::Hours => Some(api::JobNeed::MarketHours),
            _ => None,
        }
    }

    pub fn report(self, log: &Log) -> Report {
        match self {
            Self::Connection => Report::skipped("Not connected to Schwab"),
            Self::Inventory(unknown) => {
                log.note(format!("{unknown} positions with unconfirmed inventory"));
                Report::skipped("No confirmed option holdings to capture")
            }
            Self::Closed => Report::skipped("Regular option sessions are closed"),
            Self::Hours => {
                log.error("Schwab did not supply usable hours for the option holdings");
                Report::skipped("Option session hours unavailable")
            }
            Self::Storage => {
                log.error("Could not read the recorded holdings");
                Report::failed("Could not read positions")
            }
            Self::Replaced => Report::skipped("The Schwab connection changed during capture"),
        }
    }
}

pub(crate) struct Prepared {
    session: Arc<Session>,
    markets: broker::Markets,
    positions: BTreeMap<String, Vec<Holding>>,
    unknown: usize,
}

/// A contract can contribute only within its own reported regular window
/// and before its settlement cutoff. Unreported hours never imply an open.
fn window(
    leg: &api::PositionContract,
    markets: &broker::Markets,
    clock: DateTime<Utc>,
) -> std::result::Result<Option<Holding>, Block> {
    let Some(contract) = &leg.contract else {
        return Ok(None);
    };
    let expiry = &contract.expiration.key;
    let today = clock.with_timezone(&New_York).date_naive();
    let Ok(date) = expiry.date.parse::<NaiveDate>() else {
        return Ok(None);
    };
    if date < today {
        return Ok(None);
    }
    let known = market::option_windows(markets, &expiry.root).ok_or(Block::Hours)?;
    let sessions = known.iter().filter(|session| on_date(session, today));
    let mut valid = known.is_empty();
    let mut active = None;
    for session in sessions {
        valid = true;
        if session.start <= clock && clock < session.end {
            active = Some(session);
            break;
        }
    }
    if !valid {
        return Err(Block::Hours);
    }
    let Some(session) = active else {
        return Ok(None);
    };
    let mut close_at = session.end.timestamp_millis();
    if date == today {
        let OptionSession::Open(close) =
            market::option_session_from_hours(markets, date, &expiry.root)
        else {
            return Err(Block::Hours);
        };
        if let Some(settles) = market::contract(&leg.symbol, None, close)
            .ok()
            .and_then(|contract| contract.expiration.settlement_at)
        {
            close_at = close_at.min(settles);
        } else {
            return Err(Block::Hours);
        }
    }
    Ok((clock.timestamp_millis() < close_at).then(|| Holding {
        symbol: leg.symbol.clone(),
        quantity: leg.quantity,
        open_at: session.start.timestamp_millis(),
        close_at,
    }))
}

fn open_holdings(
    legs: &[api::PositionContract],
    markets: &broker::Markets,
    clock: DateTime<Utc>,
) -> (Vec<Holding>, bool) {
    let mut incomplete = false;
    let holdings = legs
        .iter()
        .filter_map(|leg| match window(leg, markets, clock) {
            Ok(holding) => holding,
            Err(_) => {
                incomplete = true;
                None
            }
        })
        .collect();
    (holdings, incomplete)
}

/// Rechecks both quantities and trading windows at the time of the write.
fn sample_holdings(
    planned: &[Holding],
    inventory: &[api::PositionContract],
    markets: &broker::Markets,
    clock: DateTime<Utc>,
) -> Option<Vec<Holding>> {
    let (current, _) = open_holdings(inventory, markets, clock);
    (!current.is_empty() && current == planned).then_some(current)
}

impl Host {
    /// Checks the queue's preconditions without starting a capture or quote read.
    pub(crate) async fn prepare_capture(&self) -> std::result::Result<Prepared, Block> {
        let session = self.session();
        if !session.store.has_grant() {
            return Err(Block::Connection);
        }
        let clock = Utc::now();
        let today = clock.with_timezone(&New_York).date_naive();
        let has_orders = self
            .0
            .db
            .read(|db| {
                Ok(
                    db.query_row("SELECT EXISTS(SELECT 1 FROM position_orders)", [], |row| {
                        row.get::<_, bool>(0)
                    })?,
                )
            })
            .map_err(|_| Block::Storage)?;
        if !has_orders {
            return Err(Block::Inventory(0));
        }
        let markets = tokio::time::timeout(
            HOURS_BUDGET,
            session.broker.market_hours(&market::MARKETS, today),
        )
        .await
        .map_err(|_| Block::Hours)?
        .map_err(|_| Block::Hours)?;
        let clock = Utc::now();
        if !Arc::ptr_eq(&session, &self.session()) {
            return Err(Block::Replaced);
        }
        if clock.with_timezone(&New_York).date_naive() != today {
            return Err(Block::Hours);
        }
        let products = ["EQO", "IND"].map(|class| market::option_product_windows(&markets, class));
        if !products.iter().flatten().any(|windows| {
            windows.iter().any(|session| {
                on_date(session, today) && session.start <= clock && clock < session.end
            })
        }) {
            return Err(
                if products.iter().all(|windows| {
                    windows.is_some_and(|windows| {
                        windows.is_empty() || windows.iter().any(|session| on_date(session, today))
                    })
                }) {
                    Block::Closed
                } else {
                    Block::Hours
                },
            );
        }
        let (inventory, unknown) = self
            .0
            .db
            .read(|db| trades::capture_inventory(db, clock))
            .map_err(|_| Block::Storage)?;
        if inventory.is_empty() {
            return Err(Block::Inventory(unknown));
        }
        let mut incomplete = false;
        let positions: BTreeMap<_, _> = inventory
            .into_iter()
            .filter_map(|(id, legs)| {
                let (open, missing_hours) = open_holdings(&legs, &markets, clock);
                incomplete |= missing_hours;
                (!open.is_empty()).then_some((id, open))
            })
            .collect();
        if positions.is_empty() {
            return Err(if incomplete {
                Block::Hours
            } else {
                Block::Closed
            });
        }
        Ok(Prepared {
            session,
            markets,
            positions,
            unknown,
        })
    }

    /// Claims eligible work under the scheduler slot and records its run identity
    /// before making quote requests. The only writer of samples owns this claim.
    pub(crate) async fn capture_prices(
        &self,
        prepared: Prepared,
        trigger: api::JobTrigger,
        scheduled_at: i64,
        log: &Log,
    ) -> Report {
        let is_scheduled = trigger == api::JobTrigger::Scheduled;
        let claim = self.0.db.write(|tx| {
            let at = crate::now();
            if !prepared
                .positions
                .values()
                .flatten()
                .any(|leg| (leg.open_at..leg.close_at).contains(&at))
            {
                return Ok(false);
            }
            Ok(tx.execute(
                "UPDATE position_capture_queue
                 SET run_id=?1, started_at=?2, trigger=?3,
                     scheduled_at=CASE WHEN ?4 THEN ?5 ELSE scheduled_at END
                 WHERE id=1",
                params![
                    log.run_id(),
                    at,
                    if is_scheduled { "scheduled" } else { "manual" },
                    is_scheduled,
                    scheduled_at
                ],
            )? != 0)
        });
        match claim {
            Ok(true) => {}
            Ok(false) => return Report::done_elsewhere("No capture occurrence is due"),
            Err(_) => return Report::failed("Could not claim the position price capture"),
        }

        log.note(format!(
            "{} positions eligible, {} with unconfirmed inventory",
            prepared.positions.len(),
            prepared.unknown
        ));
        let symbols: Vec<_> = prepared
            .positions
            .values()
            .flatten()
            .map(|leg| leg.symbol.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let (quotes, failures) = prepared.quotes(&symbols).await;
        log.note(format!(
            "Read {} of {} option quotes",
            quotes.len(),
            symbols.len()
        ));
        if failures != 0 {
            log.error(format!("{failures} quote batches failed or timed out"));
        }

        match self.commit_capture(prepared, &quotes, log.run_id()) {
            Ok(None) => Block::Replaced.report(log),
            Ok(Some(0)) => Report::skipped("No positions remained eligible at capture time"),
            Ok(Some(saved)) => {
                log.note(format!("Stored price observations for {saved} positions"));
                if failures != 0 {
                    Report::failed(format!("Captured {saved} positions with quote read errors"))
                } else {
                    Report::succeeded(format!("Captured {saved} positions"))
                }
            }
            Err(_) => Report::failed("Could not save position prices"),
        }
    }

    /// Commits only still-eligible holdings from this connection. Hold the
    /// session read lock through the commit so a token swap cannot pass it.
    fn commit_capture(
        &self,
        prepared: Prepared,
        quotes: &BTreeMap<String, api::Quote>,
        run_id: &str,
    ) -> Result<Option<usize>> {
        let session = self.0.session.read().map_err(|_| Failure::internal())?;
        if !Arc::ptr_eq(&prepared.session, &session) {
            return Ok(None);
        }
        self.0.db.write(|tx| {
            let clock = Utc::now();
            let mut saved = 0;
            for (position_id, planned) in prepared.positions {
                let Some(current) = trades::held_contracts(tx, &position_id, clock)? else {
                    continue;
                };
                let Some(current) = sample_holdings(&planned, &current, &prepared.markets, clock)
                else {
                    continue;
                };
                let at = clock.timestamp_millis();
                let prices: Vec<_> = current
                    .iter()
                    .map(|leg| leg_price(leg, quotes.get(&leg.symbol), at))
                    .collect();
                saved += tx.execute(
                    "INSERT INTO position_price_samples(position_id,captured_at,run_id,legs)
                     VALUES(?1,?2,?3,?4) ON CONFLICT(position_id,captured_at) DO NOTHING",
                    params![position_id, at, run_id, json(&prices)?],
                )?;
            }
            clear(tx, run_id)?;
            Ok(Some(saved))
        })
    }
}

impl Prepared {
    async fn quotes(&self, symbols: &[String]) -> (BTreeMap<String, api::Quote>, usize) {
        let mut quotes = self.session.streaming_prices(symbols);
        let closes: BTreeMap<_, _> = self
            .positions
            .values()
            .flatten()
            .map(|leg| (leg.symbol.as_str(), leg.close_at))
            .collect();
        let deadline = tokio::time::Instant::now() + PRICE_BUDGET;
        let missing: Vec<_> = symbols
            .iter()
            .filter(|key| !quotes.contains_key(*key))
            .map(String::as_str)
            .collect();
        let mut failures = 0;
        for batch in missing.chunks(QUOTE_BATCH) {
            let at = crate::now();
            let batch: Vec<_> = batch
                .iter()
                .copied()
                .filter(|key| closes[key] > at)
                .collect();
            let Some(close) = batch.iter().map(|key| closes[key]).max() else {
                continue;
            };
            let until_close = Duration::from_millis(close.saturating_sub(at) as u64);
            let remaining =
                until_close.min(deadline.saturating_duration_since(tokio::time::Instant::now()));
            if remaining.is_zero() {
                failures += 1;
                break;
            }
            match tokio::time::timeout(remaining, self.session.rest_prices(&batch)).await {
                Ok(Ok(received)) => quotes.extend(received),
                _ => failures += 1,
            }
        }
        (quotes, failures)
    }
}

fn leg_price(leg: &Holding, quote: Option<&api::Quote>, at: i64) -> api::PositionLegPrice {
    let feed = quote.map_or(api::FeedStatus::Unknown, |quote| {
        if quote.feed != api::FeedStatus::Live {
            return quote.feed;
        }
        match quote.quote_at {
            None => api::FeedStatus::Unknown,
            Some(time)
                if !(leg.open_at..leg.close_at).contains(&time)
                    || !(-2_000..=market::FRESH_MS).contains(&at.saturating_sub(time)) =>
            {
                api::FeedStatus::Stale
            }
            Some(_) => api::FeedStatus::Live,
        }
    });
    api::PositionLegPrice {
        symbol: leg.symbol.clone(),
        quantity: leg.quantity,
        bid: quote.and_then(|quote| quote.bid),
        ask: quote.and_then(|quote| quote.ask),
        last: quote.and_then(|quote| quote.last),
        mark: quote.and_then(|quote| quote.mark),
        quote_at: quote.and_then(|quote| quote.quote_at),
        feed,
    }
}

fn clear(db: &rusqlite::Connection, run_id: &str) -> Result<()> {
    db.execute("UPDATE position_capture_queue SET run_id=NULL, started_at=NULL, trigger=NULL WHERE id=1 AND run_id=?1", [run_id])?;
    Ok(())
}

pub(crate) fn finish(db: &Store, run_id: &str) -> Result<()> {
    db.write(|tx| clear(tx, run_id))
}

/// Takes the stopped host's incomplete execution and returns the saved cadence.
pub(crate) fn recover(db: &Store) -> Result<(Option<i64>, Option<api::JobRun>)> {
    db.write(|tx| {
        let (scheduled_at, active, at, trigger) = tx.query_row(
            "SELECT scheduled_at,run_id,started_at,trigger FROM position_capture_queue WHERE id=1",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            },
        )?;
        let Some(run_id) = active else {
            return Ok((scheduled_at, None));
        };
        let at = at.ok_or_else(Failure::internal)?;
        clear(tx, &run_id)?;
        let summary = "The host stopped during position price capture";
        Ok((
            scheduled_at,
            Some(api::JobRun {
                id: 0,
                run_id,
                run_ids: Vec::new(),
                trigger: if trigger.as_deref() == Some("manual") {
                    api::JobTrigger::Manual
                } else {
                    api::JobTrigger::Scheduled
                },
                outcome: api::JobOutcome::Failed,
                summary: summary.into(),
                started_at: at,
                last_started_at: at,
                runs: 1,
                duration_ms: 0,
                steps: vec![api::JobStep {
                    at,
                    error: true,
                    message: summary.into(),
                }],
            }),
        ))
    })
}

/// Lists whole observations in descending time order, including after close.
pub(crate) async fn history(
    State(host): State<Host>,
    Params(query): Params<api::PositionPriceHistoryRequest>,
) -> Result<Json<api::PositionPriceHistoryResponse>> {
    let limit = query.limit.unwrap_or(50).clamp(1, 200) as usize;
    host.0.db.read(|db| {
        if db
            .query_row(
                "SELECT 1 FROM tracked_positions WHERE id=?1",
                [&query.position_id],
                |row| row.get::<_, i64>(0),
            )
            .optional()?
            .is_none()
        {
            return Err(Failure::missing("Position not found"));
        }
        let mut statement = db.prepare(
            "SELECT captured_at, run_id, legs FROM position_price_samples
             WHERE position_id=?1 AND captured_at < ?2 ORDER BY captured_at DESC LIMIT ?3",
        )?;
        let mut samples = statement
            .query_map(
                params![
                    query.position_id,
                    query.before.unwrap_or(i64::MAX),
                    limit + 1
                ],
                |row| Ok((row.get(0)?, row.get(1)?, row.get::<_, String>(2)?)),
            )?
            .map(|row| {
                let (captured_at, run_id, legs) = row?;
                Ok(api::PositionPriceSample {
                    captured_at,
                    run_id,
                    legs: decode(&legs)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let next_before = if samples.len() > limit {
            samples.pop();
            samples.last().map(|sample| sample.captured_at)
        } else {
            None
        };
        Ok(Json(api::PositionPriceHistoryResponse {
            samples,
            next_before,
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn leg(symbol: &str) -> api::PositionContract {
        api::PositionContract {
            symbol: symbol.to_owned(),
            quantity: -2,
            contract: Some(market::contract(symbol, None, None).unwrap()),
            expired: false,
            closing_leg: None,
        }
    }

    fn hours(day: &str, eq_close: &str, ind_close: &str, offset: &str) -> broker::Markets {
        let session = |close: &str| {
            json!({"isOpen":true,"sessionHours":{"regularMarket":[{
                "start":format!("{day}T09:30:00{offset}"),"end":format!("{day}T{close}:00{offset}")
            }]}})
        };
        serde_json::from_value(json!({"option":{"EQO":session(eq_close),"IND":session(ind_close)}}))
            .unwrap()
    }

    #[test]
    fn uses_product_hours_and_stops_at_expiry_even_when_the_index_session_continues() {
        let markets = hours("2026-11-27", "13:00", "13:15", "-05:00");
        let expiring = leg("SPXW  261127C05000000");
        let index = leg("SPXW  261204C05000000");
        let equity = leg("SPY   261204C00500000");
        for (contract, instant, expected) in [
            (&equity, "2026-11-27T09:29:59-05:00", false),
            (&equity, "2026-11-27T09:30:00-05:00", true),
            (&equity, "2026-11-27T12:59:59-05:00", true),
            (&equity, "2026-11-27T13:00:00-05:00", false),
            (&expiring, "2026-11-27T12:59:59-05:00", true),
            (&expiring, "2026-11-27T13:00:00-05:00", false),
            (&index, "2026-11-27T13:14:59-05:00", true),
            (&index, "2026-11-27T13:15:00-05:00", false),
        ] {
            assert_eq!(
                window(contract, &markets, instant.parse().unwrap())
                    .unwrap()
                    .is_some(),
                expected,
                "{} at {instant}",
                contract.symbol
            );
        }
    }

    #[test]
    fn write_time_check_rejects_a_sample_when_the_market_closes_during_the_read() {
        let markets = hours("2026-11-27", "13:00", "13:15", "-05:00");
        let holdings = [leg("SPY   261204C00500000")];
        let before = "2026-11-27T12:59:59-05:00".parse().unwrap();
        let (planned, _) = open_holdings(&holdings, &markets, before);
        assert_eq!(planned.len(), 1);
        assert!(sample_holdings(&planned, &holdings, &markets, before).is_some());
        let close = "2026-11-27T13:00:00-05:00".parse().unwrap();
        assert!(sample_holdings(&planned, &holdings, &markets, close).is_none());
    }

    #[test]
    fn daylight_hours_are_date_specific_and_am_expiry_has_no_open_sampling_window() {
        let markets = hours("2026-07-17", "16:00", "16:15", "-04:00");
        let am = leg("SPX   260717C05000000");
        let pm = leg("SPXW  260717C05000000");
        for (contract, instant, expected) in [
            (&am, "2026-07-17T13:30:00Z", false),
            (&pm, "2026-07-17T13:30:00Z", true),
            (&pm, "2026-07-17T20:00:00Z", false),
        ] {
            assert_eq!(
                window(contract, &markets, instant.parse().unwrap())
                    .unwrap()
                    .is_some(),
                expected,
                "{} at {instant}",
                contract.symbol
            );
        }
        let later = leg("SPXW  260724C05000000");
        assert!(matches!(
            window(&later, &markets, "2026-07-20T15:00:00Z".parse().unwrap()),
            Err(Block::Hours)
        ));
        let missing: broker::Markets =
            serde_json::from_value(json!({"option":{"EQO":{"isOpen":false}}})).unwrap();
        assert!(matches!(
            window(&later, &missing, "2026-07-17T15:00:00Z".parse().unwrap()),
            Err(Block::Hours)
        ));
    }
}
