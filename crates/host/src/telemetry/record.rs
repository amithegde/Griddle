//! What may be recorded, and the rows it becomes. Every attribute is listed here
//! with its kind; anything else is dropped. Text is also checked word by word,
//! so that something shaped like a secret or an account never gets through.
use std::{
    collections::BTreeMap,
    time::{SystemTime, UNIX_EPOCH},
};

use griddle_api::{TelemetryAttributes, TelemetryLevel, TelemetryValue};
use opentelemetry::{
    Value,
    logs::AnyValue,
    trace::{SpanId, SpanKind, Status},
};
use opentelemetry_sdk::{logs::SdkLogRecord, trace::SpanData};

use super::{Lost, Stats, own};

const WORD: usize = 80;
const TEXT: usize = 200;
const REMOVED: &str = "[removed]";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Int,
    Bool,
    /// A short name from a fixed set.
    Word,
    /// A path with its variable parts already replaced by their names.
    Route,
    Uuid,
    OrderId,
    /// A fixed sentence, or a job's step or summary.
    Text,
}

/// Every attribute that is ever stored.
const ALLOWED: &[(&str, Kind)] = &[
    ("http.response.status_code", Kind::Int),
    ("griddle.stream.code", Kind::Int),
    ("griddle.retry_ms", Kind::Int),
    ("griddle.sqlite.code", Kind::Int),
    ("griddle.count", Kind::Int),
    ("code.line.number", Kind::Int),
    ("griddle.live_orders", Kind::Bool),
    ("griddle.routine", Kind::Bool),
    ("http.request.method", Kind::Word),
    ("http.route", Kind::Route),
    ("url.template", Kind::Route),
    ("error.type", Kind::Word),
    ("griddle.oauth.grant_type", Kind::Word),
    ("griddle.job.name", Kind::Word),
    ("griddle.job.trigger", Kind::Word),
    ("griddle.job.outcome", Kind::Word),
    ("griddle.order.phase", Kind::Word),
    ("griddle.order.status", Kind::Word),
    ("griddle.cancel.state", Kind::Word),
    ("griddle.stream.service", Kind::Word),
    ("griddle.stream.feed", Kind::Word),
    ("griddle.startup.stage", Kind::Word),
    ("code.file.path", Kind::Word),
    ("thread.name", Kind::Word),
    ("griddle.order.id", Kind::OrderId),
    ("griddle.preview.id", Kind::Uuid),
    ("griddle.connection.id", Kind::Uuid),
    ("griddle.reason", Kind::Text),
    ("griddle.job.summary", Kind::Text),
];

/// The listed key and its kind.
pub(super) fn allowed(key: &str) -> Option<(&'static str, Kind)> {
    ALLOWED.iter().copied().find(|(listed, _)| *listed == key)
}

#[derive(Debug, Clone)]
pub(super) struct SpanRow {
    pub trace_id: String,
    pub span_id: String,
    pub parent_span_id: Option<String>,
    /// Starts its trace in this process.
    pub local_root: bool,
    pub name: String,
    pub kind: &'static str,
    pub target: String,
    pub start_nanos: i64,
    pub end_nanos: i64,
    pub status: &'static str,
    pub attributes: TelemetryAttributes,
    /// Recorded while every trace is kept.
    pub verbose: bool,
}

impl SpanRow {
    pub fn flag(&self, key: &str) -> bool {
        self.attributes.get(key) == Some(&TelemetryValue::Bool(true))
    }
}

#[derive(Debug, Clone)]
pub(super) struct LogRow {
    pub time_nanos: i64,
    pub severity: u8,
    pub level: TelemetryLevel,
    pub event: String,
    pub target: String,
    pub body: String,
    pub trace_id: Option<String>,
    pub span_id: Option<String>,
    pub attributes: TelemetryAttributes,
    /// Recorded while repeats are kept.
    pub verbose: bool,
}

pub(super) fn span(data: SpanData, verbose: bool, stats: &Stats) -> Option<SpanRow> {
    let mut target = None;
    let mut attributes = BTreeMap::new();
    for attribute in data.attributes {
        let value = match attribute.value {
            Value::Bool(value) => Some(TelemetryValue::Bool(value)),
            Value::I64(value) => Some(TelemetryValue::Int(value)),
            Value::String(value) => Some(TelemetryValue::Text(value.as_str().to_owned())),
            _ => None,
        };
        // The layer's name for the tracing target.
        if attribute.key.as_str() == "target" {
            target = match value {
                Some(TelemetryValue::Text(value)) => Some(value),
                _ => None,
            };
            continue;
        }
        keep(&mut attributes, attribute.key.as_str(), value, stats);
    }
    let target = target.filter(|target| own(target))?;
    let parent = (data.parent_span_id != SpanId::INVALID).then_some(data.parent_span_id);
    Some(SpanRow {
        trace_id: data.span_context.trace_id().to_string(),
        span_id: data.span_context.span_id().to_string(),
        local_root: parent.is_none() || data.parent_span_is_remote,
        parent_span_id: parent.map(|parent| parent.to_string()),
        name: scrub(&data.name, TEXT, true),
        kind: match data.span_kind {
            SpanKind::Server => "server",
            SpanKind::Client => "client",
            _ => "internal",
        },
        target,
        start_nanos: nanos(data.start_time),
        end_nanos: nanos(data.end_time),
        status: match data.status {
            Status::Unset => "unset",
            Status::Ok => "ok",
            Status::Error { .. } => "error",
        },
        attributes,
        verbose,
    })
}

pub(super) fn log(record: &SdkLogRecord, verbose: bool, stats: &Stats) -> Option<LogRow> {
    let target = record.target()?.to_string();
    if !own(&target) {
        return None;
    }
    let mut attributes = BTreeMap::new();
    for (key, value) in record.attributes_iter() {
        let value = match value {
            AnyValue::Boolean(value) => Some(TelemetryValue::Bool(*value)),
            AnyValue::Int(value) => Some(TelemetryValue::Int(*value)),
            AnyValue::String(value) => Some(TelemetryValue::Text(value.as_str().to_owned())),
            _ => None,
        };
        keep(&mut attributes, key.as_str(), value, stats);
    }
    let severity = record.severity_number().map_or(0, |number| number as i32);
    let level = if severity >= super::severity(TelemetryLevel::Error) {
        TelemetryLevel::Error
    } else if severity >= super::severity(TelemetryLevel::Warning) {
        TelemetryLevel::Warning
    } else if severity >= super::severity(TelemetryLevel::Status) {
        TelemetryLevel::Status
    } else {
        TelemetryLevel::Verbose
    };
    let context = record.trace_context();
    Some(LogRow {
        time_nanos: record
            .timestamp()
            .or_else(|| record.observed_timestamp())
            .map_or_else(|| nanos(SystemTime::now()), nanos),
        severity: u8::try_from(severity).unwrap_or(0),
        level,
        event: record.event_name().unwrap_or_default().to_owned(),
        target,
        body: match record.body() {
            Some(AnyValue::String(text)) => scrub(text.as_str(), TEXT, false),
            _ => String::new(),
        },
        trace_id: context.map(|context| context.trace_id.to_string()),
        span_id: context.map(|context| context.span_id.to_string()),
        attributes,
        verbose,
    })
}

/// Adds the attribute if it is listed and its value is of the listed kind.
fn keep(
    attributes: &mut TelemetryAttributes,
    key: &str,
    value: Option<TelemetryValue>,
    stats: &Stats,
) {
    let kept = allowed(key).and_then(|(key, kind)| Some((key, checked(kind, value?)?)));
    match kept {
        Some((key, value)) => {
            attributes.insert(key.to_owned(), value);
        }
        None => stats.lose(Lost::Attribute, 1),
    }
}

fn checked(kind: Kind, value: TelemetryValue) -> Option<TelemetryValue> {
    use TelemetryValue::{Bool, Int, Text};
    match (kind, value) {
        (Kind::Int, Int(value)) => Some(Int(value)),
        (Kind::Bool, Bool(value)) => Some(Bool(value)),
        (Kind::Word, Text(value)) => Some(Text(scrub(&value, WORD, false))),
        (Kind::Route, Text(value)) => Some(Text(scrub(&value, WORD, true))),
        (Kind::Text, Text(value)) => Some(Text(scrub(&value, TEXT, false))),
        (Kind::Uuid, Text(value)) => uuid::Uuid::parse_str(&value)
            .ok()
            .map(|id| Text(id.hyphenated().to_string())),
        (Kind::OrderId, Text(value)) => {
            let (prefix, id) = value
                .strip_prefix("ord_")
                .map_or(("", value.as_str()), |id| ("ord_", id));
            uuid::Uuid::parse_str(id)
                .ok()
                .map(|id| Text(format!("{prefix}{}", id.hyphenated())))
        }
        _ => None,
    }
}

/// `text` with every word that could be a secret or an account replaced, cut to
/// `max` characters. The words of a `path` also end at each `/`.
pub(super) fn scrub(text: &str, max: usize, path: bool) -> String {
    let separator = |c: char| c.is_whitespace() || (path && c == '/');
    // A path split at each slash would hide an address.
    let cleaned: String = if path && (text.contains("://") || text.contains('@')) {
        REMOVED.to_owned()
    } else {
        text.split_inclusive(separator)
            .map(|piece| {
                let end = piece.find(separator).unwrap_or(piece.len());
                let (word, rest) = piece.split_at(end);
                if sensitive(word) {
                    format!("{REMOVED}{rest}")
                } else {
                    piece.to_owned()
                }
            })
            .collect()
    };
    cleaned.chars().take(max).collect()
}

fn sensitive(word: &str) -> bool {
    let mut digits = 0;
    let long_number = word.chars().any(|c| {
        digits = if c.is_ascii_digit() { digits + 1 } else { 0 };
        digits >= 7
    });
    let key_like = word.chars().count() >= 20
        && word.chars().any(|c| c.is_ascii_alphabetic())
        && word.chars().any(|c| c.is_ascii_digit());
    long_number || key_like || word.contains('@') || word.contains("://")
}

pub(super) fn nanos(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_nanos()).ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(key: &str, value: TelemetryValue) -> Option<TelemetryValue> {
        let stats = Stats::default();
        let mut attributes = BTreeMap::new();
        keep(&mut attributes, key, Some(value), &stats);
        let dropped = attributes.is_empty();
        assert_eq!(
            stats.lost().get("attribute").copied(),
            dropped.then_some(1),
            "{key}"
        );
        attributes.remove(key)
    }

    fn text(value: &str) -> TelemetryValue {
        TelemetryValue::Text(value.into())
    }

    #[test]
    fn only_listed_attributes_of_their_kind_are_kept() {
        assert_eq!(kept("symbol", text("SPX")), None);
        assert_eq!(kept("exception.message", text("broker said")), None);
        assert_eq!(kept("griddle.order.id", text("1234567890")), None);
        assert_eq!(kept("griddle.count", text("3")), None);
        assert_eq!(kept("griddle.reason", TelemetryValue::Int(3)), None);
        assert_eq!(
            kept("griddle.count", TelemetryValue::Int(3)),
            Some(TelemetryValue::Int(3))
        );
        assert_eq!(
            kept(
                "griddle.order.id",
                text("7F8B4A2E-1C9D-4E21-9A77-0F2C5D6E7A81")
            ),
            Some(text("7f8b4a2e-1c9d-4e21-9a77-0f2c5d6e7a81"))
        );
        assert_eq!(
            kept("error.type", text("refresh_rejected")),
            Some(text("refresh_rejected"))
        );
    }

    #[test]
    fn words_that_look_like_secrets_or_accounts_are_removed() {
        let hash = "0f".repeat(32);
        for (given, stored) in [
            (format!("account {hash} failed"), "account [removed] failed"),
            ("account 12345678".into(), "account [removed]"),
            ("see https://broker.example/x".into(), "see [removed]"),
            ("mail a@b.example now".into(), "mail [removed] now"),
            (
                "Checked 2 of 3 open orders at Thu Dec 24 21:00 ET".into(),
                "Checked 2 of 3 open orders at Thu Dec 24 21:00 ET",
            ),
        ] {
            assert_eq!(kept("griddle.reason", text(&given)), Some(text(stored)));
        }
        // A route keeps its shape; only the word that carries something goes.
        assert_eq!(
            kept(
                "url.template",
                text("/trader/v1/accounts/{account}/orders/{order}")
            ),
            Some(text("/trader/v1/accounts/{account}/orders/{order}"))
        );
        assert_eq!(
            kept("http.route", text("/trader/v1/accounts/12345678/orders")),
            Some(text("/trader/v1/accounts/[removed]/orders"))
        );
        assert_eq!(
            scrub("GET /v1/strategy-groups/rename", TEXT, true),
            "GET /v1/strategy-groups/rename"
        );
        assert_eq!(
            kept("griddle.job.name", text(&"é".repeat(100))),
            Some(text(&"é".repeat(WORD)))
        );
    }
}
