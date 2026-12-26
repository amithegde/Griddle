//! The one thread that writes the telemetry database. It records nothing about
//! itself, and whatever goes wrong with the file only loses records.
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::Ordering,
        mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError},
    },
    thread,
    time::{Duration, Instant},
};

use rusqlite::{Connection, ErrorCode, TransactionBehavior, params};

use super::{
    AVAILABLE, CORRUPT, DATABASE, Lost, Omitted, Stats, UNAVAILABLE,
    keeper::Keeper,
    record::{LogRow, SpanRow, nanos},
};

const SCHEMA: &str = include_str!("schema.sql");
const VERSION: i64 = 1;
/// Beyond this inserts fail until a cleanup makes room.
const MAX_BYTES: i64 = 1 << 30;
const BUSY: Duration = Duration::from_secs(1);
/// Rows are committed once this old, or once there are this many.
const COMMIT_EVERY: Duration = Duration::from_millis(250);
const COMMIT_ROWS: usize = 512;
/// How often held traces are looked at when nothing arrives.
const TICK: Duration = Duration::from_secs(1);
/// How long a database that cannot be used is left before trying again.
const REOPEN: Duration = Duration::from_secs(60);

pub(super) enum Message {
    Span(Box<SpanRow>),
    Log(Box<LogRow>),
    Points(Vec<PointRow>),
    /// A span has started under a caller's trace, of this ID.
    Joined(String),
    /// Commit what has arrived, then answer.
    Flush(SyncSender<()>),
    /// Commit everything, close the database, answer and end.
    Stop(SyncSender<()>),
}

impl Message {
    fn records(&self) -> u64 {
        match self {
            Self::Span(_) | Self::Log(_) => 1,
            Self::Points(points) => points.len() as u64,
            Self::Joined(_) | Self::Flush(_) | Self::Stop(_) => 0,
        }
    }
}

/// What one series gained in one export interval.
pub(super) struct PointRow {
    pub name: String,
    pub unit: String,
    pub kind: &'static str,
    /// A histogram's bounds, as JSON.
    pub bounds: Option<String>,
    /// JSON.
    pub attributes: String,
    pub start_nanos: i64,
    pub time_nanos: i64,
    pub count: i64,
    pub sum: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub buckets: Option<String>,
}

enum Row {
    Span(SpanRow),
    Log(LogRow),
    Point(PointRow),
}

/// Never waits: a full queue loses the record.
pub(super) fn offer(sender: &SyncSender<Message>, stats: &Stats, message: Message) {
    if let Err(TrySendError::Full(message)) = sender.try_send(message) {
        stats.lose(Lost::QueueFull, message.records());
    }
}

pub(super) fn start(
    directory: PathBuf,
    live: bool,
    messages: Receiver<Message>,
    stats: Arc<Stats>,
) -> io::Result<()> {
    thread::Builder::new()
        .name("griddle-telemetry".into())
        .spawn(move || run(Database::new(directory, live, stats), messages))
        .map(drop)
}

fn run(mut database: Database, messages: Receiver<Message>) {
    database.open();
    let mut keeper = Keeper::default();
    let mut rows = Vec::new();
    // When the oldest uncommitted row arrived.
    let mut since: Option<Instant> = None;
    let mut ticked = Instant::now();
    loop {
        let wait = since.map_or(TICK, |since| COMMIT_EVERY.saturating_sub(since.elapsed()));
        let mut answer = None;
        let mut stop = false;
        let message = messages.recv_timeout(wait);
        let now = Instant::now();
        match message {
            Ok(Message::Span(span)) => {
                rows.extend(keeper.span(*span, now).into_iter().map(Row::Span));
            }
            Ok(Message::Log(log)) => {
                if keeper.log(&log, now) {
                    rows.push(Row::Log(*log));
                }
            }
            Ok(Message::Points(points)) => rows.extend(points.into_iter().map(Row::Point)),
            Ok(Message::Joined(trace)) => keeper.join(trace, now),
            Ok(Message::Flush(done)) => answer = Some(done),
            Ok(Message::Stop(done)) => {
                answer = Some(done);
                stop = true;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => stop = true,
        }
        if now.saturating_duration_since(ticked) >= TICK {
            ticked = now;
            rows.extend(keeper.tick(now).into_iter().map(Row::Span));
        }
        if stop {
            rows.extend(keeper.drain().into_iter().map(Row::Span));
        }
        database
            .stats
            .omit(Omitted::Routine, std::mem::take(&mut keeper.routine));
        database
            .stats
            .omit(Omitted::Repeat, std::mem::take(&mut keeper.repeated));
        if !rows.is_empty() {
            since.get_or_insert(now);
        }
        if stop
            || answer.is_some()
            || rows.len() >= COMMIT_ROWS
            || since.is_some_and(|since| since.elapsed() >= COMMIT_EVERY)
        {
            database.commit(&rows);
            rows.clear();
            since = None;
        }
        if stop {
            drop(database);
            if let Some(done) = answer {
                let _ = done.send(());
            }
            return;
        }
        if let Some(done) = answer {
            let _ = done.send(());
        }
    }
}

struct Database {
    directory: PathBuf,
    live: bool,
    connection: Option<Connection>,
    /// The series of this run, by name and attributes.
    series: HashMap<(String, String), i64>,
    retry_at: Instant,
    /// The console has been told it could not be opened.
    told: bool,
    stats: Arc<Stats>,
}

impl Database {
    fn new(directory: PathBuf, live: bool, stats: Arc<Stats>) -> Self {
        Self {
            directory,
            live,
            connection: None,
            series: HashMap::new(),
            retry_at: Instant::now(),
            told: false,
            stats,
        }
    }

    fn open(&mut self) {
        let path = self.directory.join(DATABASE);
        let mut opened = connect(&path, self.live);
        if opened.as_ref().is_err_and(unreadable) {
            self.set_aside();
            opened = connect(&path, self.live);
        }
        match opened {
            Ok(Some((connection, run))) => {
                self.connection = Some(connection);
                self.series.clear();
                self.stats.run.store(run, Ordering::SeqCst);
                self.stats.state.store(AVAILABLE, Ordering::SeqCst);
            }
            // Someone holds it for the moment.
            Err(error) if busy(&error) => self.unavailable(BUSY),
            // Written by a newer host: left alone.
            Ok(None) | Err(_) => {
                if !std::mem::replace(&mut self.told, true) {
                    super::say_unavailable();
                }
                self.unavailable(REOPEN);
            }
        }
    }

    fn unavailable(&mut self, retry_in: Duration) {
        self.connection = None;
        self.retry_at = Instant::now() + retry_in;
        self.stats.state.store(UNAVAILABLE, Ordering::SeqCst);
    }

    /// Puts a database that cannot be read out of the way.
    fn set_aside(&mut self) {
        self.connection = None;
        let path = self.directory.join(DATABASE);
        let corrupt = self.directory.join(CORRUPT);
        let _ = std::fs::remove_file(&corrupt);
        if std::fs::rename(&path, corrupt).is_ok() {
            for suffix in ["-wal", "-shm"] {
                let _ = std::fs::remove_file(self.directory.join(format!("{DATABASE}{suffix}")));
            }
        }
    }

    fn commit(&mut self, rows: &[Row]) {
        if self.connection.is_none() && Instant::now() >= self.retry_at {
            self.open();
        }
        if rows.is_empty() {
            return;
        }
        let count = rows.len() as u64;
        let run = self.stats.run.load(Ordering::SeqCst);
        let Some(connection) = &mut self.connection else {
            self.stats.lose(Lost::Unwritable, count);
            return;
        };
        let mut written = write(connection, run, &self.series, rows);
        if written.as_ref().is_err_and(busy) {
            written = write(connection, run, &self.series, rows);
        }
        match written {
            Ok(series) => self.series.extend(series),
            Err(error) if busy(&error) => self.stats.lose(Lost::Locked, count),
            Err(error) if error.sqlite_error_code() == Some(ErrorCode::DiskFull) => {
                self.stats.lose(Lost::Full, count);
            }
            Err(error) => {
                self.stats.lose(Lost::Unwritable, count);
                if unreadable(&error) {
                    self.set_aside();
                    self.unavailable(Duration::ZERO);
                } else {
                    self.unavailable(REOPEN);
                }
            }
        }
    }
}

fn busy(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
    )
}

fn unreadable(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
    )
}

/// The database ready for this run, and the run's ID; none if it is newer.
fn connect(path: &Path, live: bool) -> rusqlite::Result<Option<(Connection, i64)>> {
    let mut connection = Connection::open(path)?;
    connection.busy_timeout(BUSY)?;
    let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version > VERSION {
        return Ok(None);
    }
    if version == 0 {
        // Only an empty database takes this, so it comes first.
        connection.execute_batch("PRAGMA auto_vacuum=INCREMENTAL;")?;
    }
    connection.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))?;
    connection.execute_batch("PRAGMA synchronous=NORMAL;")?;
    let page: i64 = connection.query_row("PRAGMA page_size", [], |row| row.get(0))?;
    connection.query_row(
        &format!("PRAGMA max_page_count={}", MAX_BYTES / page.max(1)),
        [],
        |_| Ok(()),
    )?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if version == 0 {
        transaction.execute_batch(SCHEMA)?;
    }
    let resource = serde_json::json!({
        "service.name": "griddle-host",
        "service.version": env!("CARGO_PKG_VERSION"),
        "service.instance.id": uuid::Uuid::new_v4().to_string(),
        "process.pid": std::process::id(),
        "griddle.live_orders": live,
    });
    transaction.execute(
        "INSERT INTO runs(started_unix_nano, resource) VALUES(?1, ?2)",
        params![nanos(std::time::SystemTime::now()), resource.to_string()],
    )?;
    let run = transaction.last_insert_rowid();
    transaction.commit()?;
    Ok(Some((connection, run)))
}

/// Writes `rows` in one transaction. Returns the series it added.
fn write(
    connection: &mut Connection,
    run: i64,
    known: &HashMap<(String, String), i64>,
    rows: &[Row],
) -> rusqlite::Result<HashMap<(String, String), i64>> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut added = HashMap::new();
    for row in rows {
        match row {
            Row::Span(span) => {
                transaction
                    .prepare_cached(
                        "INSERT INTO spans(run_id, trace_id, span_id, parent_span_id, local_root,
                         name, kind, target, start_unix_nano, end_unix_nano, status, attributes)
                         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                    )?
                    .execute(params![
                        run,
                        span.trace_id,
                        span.span_id,
                        span.parent_span_id,
                        span.local_root,
                        span.name,
                        span.kind,
                        span.target,
                        span.start_nanos,
                        span.end_nanos,
                        span.status,
                        json(&span.attributes),
                    ])?;
            }
            Row::Log(log) => {
                transaction
                    .prepare_cached(
                        "INSERT INTO logs(run_id, time_unix_nano, severity_number, severity_text,
                         event_name, target, body, trace_id, span_id, attributes)
                         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    )?
                    .execute(params![
                        run,
                        log.time_nanos,
                        log.severity,
                        super::level_name(log.level),
                        log.event,
                        log.target,
                        log.body,
                        log.trace_id,
                        log.span_id,
                        json(&log.attributes),
                    ])?;
            }
            Row::Point(point) => {
                let key = (point.name.clone(), point.attributes.clone());
                let series = match known.get(&key).or_else(|| added.get(&key)) {
                    Some(series) => *series,
                    None => {
                        transaction
                            .prepare_cached(
                                "INSERT INTO metric_series(run_id, name, unit, kind, bounds,
                                 attributes) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                            )?
                            .execute(params![
                                run,
                                point.name,
                                point.unit,
                                point.kind,
                                point.bounds,
                                point.attributes,
                            ])?;
                        let series = transaction.last_insert_rowid();
                        added.insert(key, series);
                        series
                    }
                };
                transaction
                    .prepare_cached(
                        "INSERT INTO metric_points(series_id, start_unix_nano, time_unix_nano,
                         count, sum, min, max, buckets) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    )?
                    .execute(params![
                        series,
                        point.start_nanos,
                        point.time_nanos,
                        point.count,
                        point.sum,
                        point.min,
                        point.max,
                        point.buckets,
                    ])?;
            }
        }
    }
    transaction.commit()?;
    Ok(added)
}

fn json(value: &impl serde::Serialize) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "{}".into())
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn a_full_queue_loses_the_record_at_once_and_counts_it() {
        let (sender, _unread) = mpsc::sync_channel(1);
        let stats = Stats::default();
        let began = Instant::now();
        for _ in 0..3 {
            offer(&sender, &stats, Message::Points(Vec::from([point()])));
        }
        assert!(began.elapsed() < Duration::from_secs(1));
        assert_eq!(stats.lost().get("queue_full"), Some(&2));
    }

    fn point() -> PointRow {
        PointRow {
            name: "griddle.events".into(),
            unit: String::new(),
            kind: "sum",
            bounds: None,
            attributes: "{}".into(),
            start_nanos: 0,
            time_nanos: 0,
            count: 1,
            sum: 1.0,
            min: None,
            max: None,
            buckets: None,
        }
    }
}
