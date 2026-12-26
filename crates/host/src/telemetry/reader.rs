//! What was recorded, read back: by the running host's routes, and by
//! `griddle-host --telemetry` when no host runs.
use std::{collections::BTreeMap, path::Path, time::Duration};

use axum::{
    Json,
    extract::{Query, State},
    http::{StatusCode, Uri},
};
use griddle_api::{
    ErrorCode, TelemetryAttributes, TelemetryLevel, TelemetryLevelRequest, TelemetryLevelResponse,
    TelemetryLog, TelemetryLogsRequest, TelemetryLogsResponse, TelemetryMetricsRequest,
    TelemetryMetricsResponse, TelemetryPoint, TelemetryRun, TelemetrySeries, TelemetrySpan,
    TelemetryStatusResponse, TelemetryTraceRequest, TelemetryTraceResponse, TelemetryTracesRequest,
    TelemetryTracesResponse, telemetry_routes,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, params};
use serde::{Serialize, de::DeserializeOwned};

use super::{AVAILABLE, DATABASE, Telemetry, record, severity, writer::Message};
use crate::{Body, Failure, Host, Params, now};

/// How long a read waits for what was just recorded to be written.
const FLUSH_WAIT: Duration = Duration::from_millis(500);
/// The window read when none is asked for.
const HOUR: i64 = 3_600_000;
const LIMIT: u32 = 100;
const MAX_LIMIT: u32 = 1_000;
/// The most spans or logs one trace is read with.
const TRACE_ROWS: u32 = 10_000;
const RUNS: u32 = 5;
const MINUTES: u32 = 15;
const MAX_MINUTES: u32 = 240;

#[derive(Debug)]
pub(super) enum ReadError {
    Invalid(&'static str),
    Unavailable,
    Failed,
}

impl From<rusqlite::Error> for ReadError {
    fn from(_: rusqlite::Error) -> Self {
        Self::Failed
    }
}

impl From<ReadError> for Failure {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::Invalid(message) => Self::invalid(message),
            ReadError::Unavailable => Self(
                StatusCode::SERVICE_UNAVAILABLE,
                ErrorCode::Internal,
                "Telemetry is unavailable",
            ),
            ReadError::Failed => Self::internal(),
        }
    }
}

type Result<T> = std::result::Result<T, ReadError>;

/// The database, if this host can read it. Never creates it.
fn connect(directory: &Path) -> Result<Connection> {
    let open = || -> rusqlite::Result<Option<Connection>> {
        // Writable, so that what a killed host left in the log can be read.
        let connection = Connection::open_with_flags(
            directory.join(DATABASE),
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        connection.busy_timeout(Duration::from_secs(1))?;
        connection.execute_batch("PRAGMA query_only=ON;")?;
        let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        Ok((version == 1).then_some(connection))
    };
    open().ok().flatten().ok_or(ReadError::Unavailable)
}

fn limit(requested: Option<u32>) -> Result<u32> {
    let limit = requested.unwrap_or(LIMIT);
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(ReadError::Invalid("limit must be 1 to 1000"));
    }
    Ok(limit)
}

fn trace_id(given: &str) -> Result<String> {
    if given.len() == 32 && given.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(given.to_ascii_lowercase())
    } else {
        Err(ReadError::Invalid("traceId must be 32 hex digits"))
    }
}

fn nanos(millis: i64) -> i64 {
    millis.saturating_mul(1_000_000)
}

fn millis(nanos: i64) -> i64 {
    nanos / 1_000_000
}

/// The start of the window, which is the last hour unless one is given.
fn start(from: Option<i64>, to: Option<i64>) -> i64 {
    nanos(from.unwrap_or_else(|| to.unwrap_or_else(now).saturating_sub(HOUR)))
}

/// The end of the window, the whole of its last millisecond.
fn end(to: Option<i64>) -> i64 {
    to.map_or(i64::MAX, |to| nanos(to).saturating_add(999_999))
}

fn attributes(row: &Row, column: usize) -> rusqlite::Result<TelemetryAttributes> {
    let text: String = row.get(column)?;
    Ok(serde_json::from_str(&text).unwrap_or_default())
}

const LOG: &str = "SELECT id, run_id, time_unix_nano, severity_number, event_name, target, body,
     trace_id, span_id, attributes FROM logs";

fn log(row: &Row) -> rusqlite::Result<TelemetryLog> {
    let number: i32 = row.get(3)?;
    Ok(TelemetryLog {
        id: row.get(0)?,
        run_id: row.get(1)?,
        logged_at: millis(row.get(2)?),
        level: [
            TelemetryLevel::Error,
            TelemetryLevel::Warning,
            TelemetryLevel::Status,
        ]
        .into_iter()
        .find(|level| number >= severity(*level))
        .unwrap_or(TelemetryLevel::Verbose),
        event: row.get(4)?,
        target: row.get(5)?,
        body: row.get(6)?,
        trace_id: row.get(7)?,
        span_id: row.get(8)?,
        attributes: attributes(row, 9)?,
    })
}

const SPAN: &str = "SELECT id, run_id, trace_id, span_id, parent_span_id, name, kind, target,
     start_unix_nano, end_unix_nano, status, attributes FROM spans";

fn span(row: &Row) -> rusqlite::Result<TelemetrySpan> {
    let (start, end): (i64, i64) = (row.get(8)?, row.get(9)?);
    Ok(TelemetrySpan {
        id: row.get(0)?,
        run_id: row.get(1)?,
        trace_id: row.get(2)?,
        span_id: row.get(3)?,
        parent_span_id: row.get(4)?,
        name: row.get(5)?,
        kind: row.get(6)?,
        target: row.get(7)?,
        started_at: millis(start),
        duration_us: u64::try_from(end.saturating_sub(start) / 1_000).unwrap_or(0),
        status: row.get(10)?,
        attributes: attributes(row, 11)?,
    })
}

fn read_logs(db: &Connection, request: &TelemetryLogsRequest) -> Result<TelemetryLogsResponse> {
    let limit = limit(request.limit)?;
    let trace = request.trace_id.as_deref().map(trace_id).transpose()?;
    // A trace is read whole, however old.
    let from = match (&trace, request.from) {
        (Some(_), None) => i64::MIN,
        (_, from) => start(from, request.to),
    };
    let attribute = request
        .attribute
        .as_deref()
        .map(|given| {
            let (key, value) = given
                .split_once('=')
                .ok_or(ReadError::Invalid("attribute must be KEY=VALUE"))?;
            let (key, kind) =
                record::allowed(key).ok_or(ReadError::Invalid("no such attribute is recorded"))?;
            // SQLite reads JSON booleans as 1 and 0.
            let value = match (kind, value) {
                (record::Kind::Bool, "true") => "1",
                (record::Kind::Bool, "false") => "0",
                (_, value) => value,
            };
            Ok::<_, ReadError>((format!("$.\"{key}\""), value))
        })
        .transpose()?;
    let (path, value) = attribute.unzip();
    let mut query = db.prepare(&format!(
        "{LOG} WHERE time_unix_nano BETWEEN ?1 AND ?2 AND severity_number >= ?3
         AND (?4 IS NULL OR trace_id = ?4) AND (?5 IS NULL OR event_name = ?5)
         AND (?6 IS NULL OR CAST(json_extract(attributes, ?6) AS TEXT) = ?7)
         AND (?8 IS NULL OR id < ?8) ORDER BY id DESC LIMIT ?9"
    ))?;
    let logs = query
        .query_map(
            params![
                from,
                end(request.to),
                request.level.map_or(0, severity),
                trace,
                request.event,
                path,
                value,
                request.before,
                limit,
            ],
            log,
        )?
        .collect::<rusqlite::Result<_>>()?;
    Ok(TelemetryLogsResponse { logs })
}

fn read_traces(
    db: &Connection,
    request: &TelemetryTracesRequest,
) -> Result<TelemetryTracesResponse> {
    let limit = limit(request.limit)?;
    let mut query = db.prepare(&format!(
        "{SPAN} AS root WHERE local_root AND start_unix_nano BETWEEN ?1 AND ?2
         AND (?3 IS NULL OR instr(name, ?3) > 0)
         AND (NOT ?4 OR EXISTS (SELECT 1 FROM spans WHERE trace_id = root.trace_id
              AND status = 'error'))
         AND end_unix_nano - start_unix_nano >= ?5
         AND (?6 IS NULL OR id < ?6) ORDER BY id DESC LIMIT ?7"
    ))?;
    let slower = request.min_duration_ms.map_or(0, |minimum| {
        nanos(i64::try_from(minimum).unwrap_or(i64::MAX))
    });
    let traces = query
        .query_map(
            params![
                start(request.from, request.to),
                end(request.to),
                request.name,
                request.errors_only.unwrap_or(false),
                slower,
                request.before,
                limit,
            ],
            span,
        )?
        .collect::<rusqlite::Result<_>>()?;
    Ok(TelemetryTracesResponse { traces })
}

fn read_trace(db: &Connection, request: &TelemetryTraceRequest) -> Result<TelemetryTraceResponse> {
    let trace = trace_id(&request.trace_id)?;
    let spans = db
        .prepare(&format!(
            "{SPAN} WHERE trace_id = ?1 ORDER BY start_unix_nano, id LIMIT ?2"
        ))?
        .query_map(params![trace, TRACE_ROWS], span)?
        .collect::<rusqlite::Result<_>>()?;
    let logs = db
        .prepare(&format!("{LOG} WHERE trace_id = ?1 ORDER BY id LIMIT ?2"))?
        .query_map(params![trace, TRACE_ROWS], log)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(TelemetryTraceResponse {
        trace_id: trace,
        spans,
        logs,
    })
}

fn read_series(
    db: &Connection,
    request: &TelemetryMetricsRequest,
) -> Result<TelemetryMetricsResponse> {
    let limit = limit(request.limit)?;
    let points = request.points.unwrap_or(false);
    // The oldest point returned, by time and then row, if some must be left out.
    let oldest: Option<(i64, i64)> = if points {
        db.query_row(
            "SELECT p.time_unix_nano, p.rowid
             FROM metric_points p JOIN metric_series s ON s.id = p.series_id
             WHERE p.time_unix_nano BETWEEN ?1 AND ?2 AND (?3 IS NULL OR s.name = ?3)
             ORDER BY p.time_unix_nano DESC, p.rowid DESC LIMIT 1 OFFSET ?4",
            params![
                start(request.from, request.to),
                end(request.to),
                request.name,
                limit - 1,
            ],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
    } else {
        None
    };
    let mut truncated = false;
    let mut query = db.prepare(
        "SELECT s.id, s.run_id, s.name, s.unit, s.kind, s.bounds, s.attributes,
         p.start_unix_nano, p.time_unix_nano, p.count, p.sum, p.min, p.max, p.buckets, p.rowid
         FROM metric_points p JOIN metric_series s ON s.id = p.series_id
         WHERE p.time_unix_nano BETWEEN ?1 AND ?2 AND (?3 IS NULL OR s.name = ?3)
         ORDER BY s.name, s.id, p.time_unix_nano",
    )?;
    let mut rows = query.query(params![
        start(request.from, request.to),
        end(request.to),
        request.name,
    ])?;
    let mut series: Vec<TelemetrySeries> = Vec::new();
    let mut current = None;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        if current != Some(id) {
            current = Some(id);
            let bounds: Option<String> = row.get(5)?;
            series.push(TelemetrySeries {
                run_id: row.get(1)?,
                name: row.get(2)?,
                unit: row.get(3)?,
                kind: row.get(4)?,
                attributes: attributes(row, 6)?,
                count: 0,
                sum: 0.0,
                min: None,
                max: None,
                bounds: bounds.and_then(|bounds| serde_json::from_str(&bounds).ok()),
                buckets: None,
                points: points.then(Vec::new),
            });
        }
        let Some(total) = series.last_mut() else {
            continue;
        };
        let buckets: Option<String> = row.get(13)?;
        let point = TelemetryPoint {
            started_at: millis(row.get(7)?),
            ended_at: millis(row.get(8)?),
            count: row.get::<_, i64>(9)?.max(0) as u64,
            sum: row.get(10)?,
            min: row.get(11)?,
            max: row.get(12)?,
            buckets: buckets.and_then(|buckets| serde_json::from_str(&buckets).ok()),
        };
        total.count += point.count;
        total.sum += point.sum;
        total.min = [total.min, point.min]
            .into_iter()
            .flatten()
            .reduce(f64::min);
        total.max = [total.max, point.max]
            .into_iter()
            .flatten()
            .reduce(f64::max);
        if let Some(added) = &point.buckets {
            let buckets = total.buckets.get_or_insert_with(|| vec![0; added.len()]);
            for (sum, count) in buckets.iter_mut().zip(added) {
                *sum += count;
            }
        }
        if let Some(points) = &mut total.points {
            let at = (row.get::<_, i64>(8)?, row.get::<_, i64>(14)?);
            if oldest.is_some_and(|oldest| at < oldest) {
                truncated = true;
            } else {
                points.push(point);
            }
        }
    }
    Ok(TelemetryMetricsResponse { series, truncated })
}

/// Everything the database itself can say; the rest is the running host's.
fn read_status(directory: &Path) -> TelemetryStatusResponse {
    let size = ["", "-wal"]
        .iter()
        .filter_map(|suffix| std::fs::metadata(directory.join(format!("{DATABASE}{suffix}"))).ok())
        .filter(std::fs::Metadata::is_file)
        .map(|file| file.len())
        .sum();
    let read = || -> Result<(Option<i64>, Vec<TelemetryRun>)> {
        let db = connect(directory)?;
        let oldest: Option<i64> =
            db.query_row("SELECT min(time_unix_nano) FROM logs", [], |row| row.get(0))?;
        let runs = db
            .prepare("SELECT id, started_unix_nano, resource FROM runs ORDER BY id DESC LIMIT ?1")?
            .query_map([RUNS], |row| {
                Ok(TelemetryRun {
                    id: row.get(0)?,
                    started_at: millis(row.get(1)?),
                    attributes: attributes(row, 2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok((oldest.map(millis), runs))
    };
    let read = read();
    let available = read.is_ok();
    let (oldest_log_at, runs) = read.unwrap_or_default();
    TelemetryStatusResponse {
        available,
        level: None,
        level_expires_at: None,
        size_bytes: size,
        oldest_log_at,
        dropped: BTreeMap::new(),
        suppressed: BTreeMap::new(),
        runs,
    }
}

impl Telemetry {
    /// What this host can say of its own telemetry, after writing what it has.
    fn report(&self) -> TelemetryStatusResponse {
        let Some(inner) = self.inner() else {
            return TelemetryStatusResponse {
                available: false,
                level: None,
                level_expires_at: None,
                size_bytes: 0,
                oldest_log_at: None,
                dropped: BTreeMap::new(),
                suppressed: BTreeMap::new(),
                runs: Vec::new(),
            };
        };
        inner.link.ask(Message::Flush, FLUSH_WAIT);
        let mut status = read_status(&inner.directory);
        status.available &= inner
            .link
            .stats
            .state
            .load(std::sync::atomic::Ordering::SeqCst)
            == AVAILABLE;
        let (level, expires_at) = inner.link.levels.current();
        status.level = Some(level);
        status.level_expires_at = expires_at;
        status.dropped = inner.link.stats.lost();
        status.suppressed = inner.link.stats.omitted();
        status
    }

    /// Writes what has been recorded, then runs `query` on the database.
    async fn query<T: Send + 'static>(
        &self,
        query: impl FnOnce(&Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let telemetry = self.clone();
        tokio::task::spawn_blocking(move || {
            let inner = telemetry.inner().ok_or(ReadError::Unavailable)?;
            inner.link.ask(Message::Flush, FLUSH_WAIT);
            query(&connect(&inner.directory)?)
        })
        .await
        .map_err(|_| ReadError::Failed)?
    }
}

pub(crate) async fn status(
    State(host): State<Host>,
) -> crate::Result<Json<TelemetryStatusResponse>> {
    let telemetry = host.telemetry().clone();
    let status = tokio::task::spawn_blocking(move || telemetry.report())
        .await
        .map_err(|_| Failure::internal())?;
    Ok(Json(status))
}

pub(crate) async fn logs(
    State(host): State<Host>,
    Params(request): Params<TelemetryLogsRequest>,
) -> crate::Result<Json<TelemetryLogsResponse>> {
    let read = host
        .telemetry()
        .query(move |db| read_logs(db, &request))
        .await?;
    Ok(Json(read))
}

pub(crate) async fn traces(
    State(host): State<Host>,
    Params(request): Params<TelemetryTracesRequest>,
) -> crate::Result<Json<TelemetryTracesResponse>> {
    let read = host
        .telemetry()
        .query(move |db| read_traces(db, &request))
        .await?;
    Ok(Json(read))
}

pub(crate) async fn trace(
    State(host): State<Host>,
    Params(request): Params<TelemetryTraceRequest>,
) -> crate::Result<Json<TelemetryTraceResponse>> {
    let read = host
        .telemetry()
        .query(move |db| read_trace(db, &request))
        .await?;
    Ok(Json(read))
}

pub(crate) async fn metric_series(
    State(host): State<Host>,
    Params(request): Params<TelemetryMetricsRequest>,
) -> crate::Result<Json<TelemetryMetricsResponse>> {
    // The latest points are still in the meter.
    let telemetry = host.telemetry().clone();
    tokio::task::spawn_blocking(move || telemetry.flush(FLUSH_WAIT))
        .await
        .map_err(|_| Failure::internal())?;
    let read = host
        .telemetry()
        .query(move |db| read_series(db, &request))
        .await?;
    Ok(Json(read))
}

pub(crate) async fn set_level(
    State(host): State<Host>,
    Body(request): Body<TelemetryLevelRequest>,
) -> crate::Result<Json<TelemetryLevelResponse>> {
    let minutes = request.minutes.unwrap_or(MINUTES);
    if !(1..=MAX_MINUTES).contains(&minutes) {
        return Err(Failure::invalid("minutes must be 1 to 240"));
    }
    let inner = host
        .telemetry()
        .inner()
        .ok_or_else(|| Failure::from(ReadError::Unavailable))?;
    inner
        .link
        .levels
        .set(request.level, Duration::from_secs(u64::from(minutes) * 60));
    let (level, level_expires_at) = inner.link.levels.current();
    Ok(Json(TelemetryLevelResponse {
        level,
        level_expires_at,
    }))
}

fn query<T: DeserializeOwned>(uri: &Uri) -> std::result::Result<T, &'static str> {
    Query::try_from_uri(uri)
        .map(|Query(value)| value)
        .map_err(|_| "Invalid query parameters")
}

fn text(read: Result<impl Serialize>) -> std::result::Result<String, &'static str> {
    match read {
        Ok(value) => serde_json::to_string(&value).map_err(|_| "Could not encode what was read"),
        Err(ReadError::Invalid(message)) => Err(message),
        Err(ReadError::Unavailable) => Err("No telemetry can be read"),
        Err(ReadError::Failed) => Err("Telemetry could not be read"),
    }
}

/// What a route below `/v1/telemetry` would answer, read from `directory` with
/// no host running: `status`, `logs?level=warning`, `trace?traceId=…`.
pub fn read_offline(
    directory: &Path,
    path_and_query: &str,
) -> std::result::Result<String, &'static str> {
    const USAGE: &str = "Expected status, logs, traces, trace or metrics, with an optional ?query";
    if path_and_query.starts_with('/') {
        return Err(USAGE);
    }
    let uri: Uri = format!("http://offline/{path_and_query}")
        .parse()
        .map_err(|_| USAGE)?;
    let route = match uri.path() {
        "/status" => telemetry_routes::STATUS,
        "/logs" => telemetry_routes::LOGS,
        "/traces" => telemetry_routes::TRACES,
        "/trace" => telemetry_routes::TRACE,
        "/metrics" => telemetry_routes::METRICS,
        _ => return Err(USAGE),
    };
    if route == telemetry_routes::STATUS {
        return text(Ok(read_status(directory)));
    }
    let db = connect(directory).map_err(|_| "No telemetry can be read")?;
    match route {
        telemetry_routes::LOGS => text(read_logs(&db, &query(&uri)?)),
        telemetry_routes::TRACES => text(read_traces(&db, &query(&uri)?)),
        telemetry_routes::TRACE => text(read_trace(&db, &query(&uri)?)),
        _ => text(read_series(&db, &query(&uri)?)),
    }
}
