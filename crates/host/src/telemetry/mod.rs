//! The host's OpenTelemetry pipeline. Code calls `tracing` macros; two layers
//! turn spans and events into OpenTelemetry records, which this module's
//! processors clean, count and hand to one writer thread.
//!
//! Nothing here may hold a secret, an account or broker text (see `record`),
//! and nothing here may make a caller wait or fail.
mod keeper;
mod metrics;
mod reader;
mod record;
mod retention;
mod writer;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU64, Ordering},
        mpsc::{self, SyncSender, TrySendError},
    },
    time::{Duration, Instant},
};

use griddle_api::TelemetryLevel;
use opentelemetry::{
    Context, InstrumentationScope,
    logs::Severity,
    trace::{Span as _, TraceContextExt, TracerProvider},
};
use opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge;
use opentelemetry_sdk::{
    error::OTelSdkResult,
    logs::{LogProcessor, SdkLogRecord, SdkLoggerProvider},
    metrics::SdkMeterProvider,
    trace::{Sampler, SdkTracerProvider, Span, SpanData, SpanProcessor},
};
use tracing::{Level, level_filters::LevelFilter};
use tracing_subscriber::{Layer, Registry, filter::filter_fn, layer::SubscriberExt};

pub use reader::read_offline;
pub(crate) use reader::{logs, metric_series, set_level, status, trace, traces};

use metrics::Instruments;
use writer::Message;

const DATABASE: &str = "telemetry.sqlite3";
/// Where a database that cannot be read is put, replacing an earlier one.
const CORRUPT: &str = "telemetry-corrupt.sqlite3";
/// Records waiting for the writer; more are dropped.
const QUEUE: usize = 8_192;
/// How long the host waits at shutdown for telemetry to be written.
const SHUTDOWN: Duration = Duration::from_secs(2);

/// The host's telemetry. Clones share one pipeline; `off` records nothing.
#[derive(Clone)]
pub struct Telemetry(Option<Arc<Inner>>);

struct Inner {
    dispatch: tracing::Dispatch,
    meter: SdkMeterProvider,
    link: Link,
    directory: PathBuf,
    /// The host is stopping, so a cleanup in hand should end.
    stopping: AtomicBool,
}

/// What the processors share.
#[derive(Clone)]
struct Link {
    sender: SyncSender<Message>,
    stats: Arc<Stats>,
    levels: Arc<Levels>,
    instruments: Arc<Instruments>,
}

impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Link")
    }
}

/// Why a record was lost.
#[derive(Debug, Clone, Copy)]
enum Lost {
    QueueFull,
    Locked,
    Full,
    Unwritable,
    Attribute,
}

const LOST: [&str; 5] = ["queue_full", "locked", "full", "unwritable", "attribute"];

/// Why a record was left out on purpose.
#[derive(Debug, Clone, Copy)]
enum Omitted {
    Routine,
    Repeat,
}

const OMITTED: [&str; 2] = ["routine", "repeat"];

/// The writer's state, 0 until it has tried to open the database.
const AVAILABLE: u8 = 1;
const UNAVAILABLE: u8 = 2;

/// What the writer and the processors report about themselves.
#[derive(Default)]
struct Stats {
    lost: [AtomicU64; LOST.len()],
    omitted: [AtomicU64; OMITTED.len()],
    /// Whether the database can be used.
    state: AtomicU8,
    /// This process's row in `runs`, once there is one.
    run: AtomicI64,
}

impl Stats {
    fn lose(&self, why: Lost, records: u64) {
        self.lost[why as usize].fetch_add(records, Ordering::Relaxed);
    }

    fn omit(&self, why: Omitted, records: u64) {
        self.omitted[why as usize].fetch_add(records, Ordering::Relaxed);
    }

    fn lost(&self) -> BTreeMap<String, u64> {
        counted(&LOST, &self.lost)
    }

    fn omitted(&self) -> BTreeMap<String, u64> {
        counted(&OMITTED, &self.omitted)
    }
}

fn counted(names: &[&str], counts: &[AtomicU64]) -> BTreeMap<String, u64> {
    names
        .iter()
        .zip(counts)
        .map(|(name, count)| ((*name).to_owned(), count.load(Ordering::Relaxed)))
        .filter(|(_, count)| *count > 0)
        .collect()
}

/// The level stored now: the one the host started with, or a passing other.
struct Levels {
    start: TelemetryLevel,
    raised: Mutex<Option<Raised>>,
}

#[derive(Clone, Copy)]
struct Raised {
    level: TelemetryLevel,
    until: tokio::time::Instant,
    /// The same moment by the wall clock, to report.
    until_wall: i64,
}

impl Levels {
    fn current(&self) -> (TelemetryLevel, Option<i64>) {
        let mut raised = self.raised.lock().unwrap_or_else(PoisonError::into_inner);
        if raised.is_some_and(|raised| raised.until <= tokio::time::Instant::now()) {
            *raised = None;
        }
        raised.map_or((self.start, None), |raised| {
            (raised.level, Some(raised.until_wall))
        })
    }

    fn set(&self, level: TelemetryLevel, lasts: Duration) {
        *self.raised.lock().unwrap_or_else(PoisonError::into_inner) =
            (level != self.start).then(|| Raised {
                level,
                until: tokio::time::Instant::now() + lasts,
                until_wall: crate::now() + lasts.as_millis() as i64,
            });
    }
}

/// The word a level is stored and shown as.
fn level_name(level: TelemetryLevel) -> &'static str {
    match level {
        TelemetryLevel::Verbose => "verbose",
        TelemetryLevel::Status => "status",
        TelemetryLevel::Warning => "warning",
        TelemetryLevel::Error => "error",
    }
}

fn severity(level: TelemetryLevel) -> i32 {
    match level {
        TelemetryLevel::Verbose => Severity::Debug as i32,
        TelemetryLevel::Status => Severity::Info as i32,
        TelemetryLevel::Warning => Severity::Warn as i32,
        TelemetryLevel::Error => Severity::Error as i32,
    }
}

/// Only Griddle's own code is recorded. A library's spans and events may carry
/// what it sends, such as the access token in a streamer login.
fn own(target: &str) -> bool {
    ["griddle_host", "griddle_schwab"].iter().any(|name| {
        target
            .strip_prefix(name)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
    })
}

#[derive(Debug)]
struct Spans(Link);

impl SpanProcessor for Spans {
    fn on_start(&self, span: &mut Span, parent: &Context) {
        // Said at the start, so that the writer knows before the span's logs.
        if parent.span().span_context().is_remote() {
            let trace = span.span_context().trace_id().to_string();
            writer::offer(&self.0.sender, &self.0.stats, Message::Joined(trace));
        }
    }

    fn on_end(&self, span: SpanData) {
        let verbose = self.0.levels.current().0 == TelemetryLevel::Verbose;
        if let Some(row) = record::span(span, verbose, &self.0.stats) {
            self.0.instruments.span(&row);
            writer::offer(&self.0.sender, &self.0.stats, Message::Span(Box::new(row)));
        }
    }

    fn force_flush(&self) -> OTelSdkResult {
        Ok(())
    }

    fn shutdown_with_timeout(&self, _timeout: Duration) -> OTelSdkResult {
        Ok(())
    }
}

#[derive(Debug)]
struct Logs(Link);

impl LogProcessor for Logs {
    fn emit(&self, data: &mut SdkLogRecord, _scope: &InstrumentationScope) {
        let verbose = self.0.levels.current().0 == TelemetryLevel::Verbose;
        if let Some(row) = record::log(data, verbose, &self.0.stats) {
            self.0.instruments.event(&row);
            writer::offer(&self.0.sender, &self.0.stats, Message::Log(Box::new(row)));
        }
    }

    fn force_flush(&self) -> OTelSdkResult {
        Ok(())
    }

    fn shutdown_with_timeout(&self, _timeout: Duration) -> OTelSdkResult {
        Ok(())
    }

    fn event_enabled(&self, level: Severity, _target: &str, _name: Option<&str>) -> bool {
        level as i32 >= severity(self.0.levels.current().0)
    }
}

impl Telemetry {
    /// Records into `directory`, storing `level` and what is more severe. A
    /// writer thread opens the database, so this neither waits nor fails.
    pub fn open(directory: &Path, level: TelemetryLevel, live: bool) -> Self {
        let (sender, receiver) = mpsc::sync_channel(QUEUE);
        let stats = Arc::new(Stats::default());
        if writer::start(directory.to_owned(), live, receiver, stats.clone()).is_err() {
            say_unavailable();
            return Self::off();
        }
        let (meter, instruments) = metrics::provider(sender.clone(), stats.clone());
        let link = Link {
            sender,
            stats,
            levels: Arc::new(Levels {
                start: level,
                raised: Mutex::new(None),
            }),
            instruments: Arc::new(instruments),
        };
        let tracer = SdkTracerProvider::builder()
            .with_sampler(Sampler::AlwaysOn)
            .with_span_processor(Spans(link.clone()))
            .build()
            .tracer("griddle");
        let logger = SdkLoggerProvider::builder()
            .with_log_processor(Logs(link.clone()))
            .build();
        // Spans only: an event would otherwise be stored a second time.
        let spans = tracing_opentelemetry::layer()
            .with_tracer(tracer)
            .with_location(false)
            .with_threads(false)
            .with_tracked_inactivity(false)
            .with_filter(filter_fn(|data| data.is_span() && own(data.target())));
        let events = OpenTelemetryTracingBridge::new(&logger).with_filter(
            filter_fn(|data| {
                data.is_event() && own(data.target()) && *data.level() <= Level::DEBUG
            })
            .with_max_level_hint(LevelFilter::DEBUG),
        );
        let dispatch = tracing::Dispatch::new(Registry::default().with(spans).with(events));
        Self(Some(Arc::new(Inner {
            dispatch,
            meter,
            link,
            directory: directory.to_owned(),
            stopping: AtomicBool::new(false),
        })))
    }

    /// Records nothing.
    pub fn off() -> Self {
        Self(None)
    }

    /// What `tracing` calls go through to be recorded.
    pub fn dispatch(&self) -> tracing::Dispatch {
        self.0
            .as_ref()
            .map_or_else(tracing::Dispatch::none, |inner| inner.dispatch.clone())
    }

    /// Makes this the process's recorder, panics included. Only the binary
    /// does this, once.
    pub fn install(&self) {
        if self.0.is_none() || tracing::dispatcher::set_global_default(self.dispatch()).is_err() {
            return;
        }
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |panic| {
            // Never the message, which may quote anything.
            let (file, line) = panic
                .location()
                .map(|at| (last_two(at.file()), at.line()))
                .unwrap_or_default();
            tracing::error!(name: "panic", { "code.file.path" = file, "code.line.number" = line, "thread.name" = std::thread::current().name().unwrap_or("unnamed") }, "A thread panicked");
            previous(panic);
        }));
    }

    /// Writes what has been recorded so far. False if it could not be done
    /// within `wait`.
    pub fn flush(&self, wait: Duration) -> bool {
        let Some(inner) = &self.0 else {
            return true;
        };
        let _ = inner.meter.force_flush();
        inner.link.ask(Message::Flush, wait)
    }

    /// Writes everything and closes the database.
    pub fn shutdown(&self) {
        let Some(inner) = &self.0 else {
            return;
        };
        // A cleanup runs on a blocking thread, which the runtime waits for.
        inner.stopping.store(true, Ordering::SeqCst);
        let began = Instant::now();
        // The last metric points first. The SDK may wait longer than we do.
        let meter = inner.meter.clone();
        let (done, exported) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let _ = meter.shutdown();
            let _ = done.send(());
        });
        let _ = exported.recv_timeout(SHUTDOWN / 2);
        inner
            .link
            .ask(Message::Stop, SHUTDOWN.saturating_sub(began.elapsed()));
    }

    fn inner(&self) -> Option<&Inner> {
        self.0.as_deref()
    }
}

impl Link {
    /// Sends what the writer answers, waiting `wait` at most for room and answer.
    fn ask(&self, message: impl Fn(SyncSender<()>) -> Message, wait: Duration) -> bool {
        let deadline = Instant::now() + wait;
        let (reply, answered) = mpsc::sync_channel(1);
        let mut next = message(reply);
        while let Err(error) = self.sender.try_send(next) {
            let TrySendError::Full(unsent) = error else {
                return false;
            };
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
            next = unsent;
        }
        answered
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .is_ok()
    }
}

/// Tells the person at the terminal, who has no telemetry to read it in.
fn say_unavailable() {
    eprintln!("Telemetry is unavailable; Griddle runs without it.");
}

/// The last two components of a source path: enough to find it, without the
/// directories of the machine that built it.
fn last_two(path: &str) -> String {
    let mut parts: Vec<_> = path.rsplit(['/', '\\']).take(2).collect();
    parts.reverse();
    parts.join("/")
}
