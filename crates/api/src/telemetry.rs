//! The host's own telemetry: what it recorded about requests, broker calls,
//! jobs and orders. No text here carries a token, credential, account, address,
//! path or broker message. The web app does not read it.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::UnixMillis;

pub mod telemetry_routes {
    /// Everything below this is also what `griddle-host --telemetry` reads.
    pub const STATUS: &str = "/v1/telemetry"; // GET
    pub const LOGS: &str = "/v1/telemetry/logs"; // GET
    pub const TRACES: &str = "/v1/telemetry/traces"; // GET
    pub const TRACE: &str = "/v1/telemetry/trace"; // GET
    pub const METRICS: &str = "/v1/telemetry/metrics"; // GET
    pub const LEVEL: &str = "/v1/telemetry/level"; // POST
}

/// From the most detailed to the most severe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TelemetryLevel {
    Verbose,
    Status,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TelemetryValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
}

pub type TelemetryAttributes = BTreeMap<String, TelemetryValue>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryStatusResponse {
    /// The telemetry database can be used.
    pub available: bool,
    /// What is stored now; null when read from a stopped host.
    pub level: Option<TelemetryLevel>,
    /// When the level returns to the one the host started with.
    pub level_expires_at: Option<UnixMillis>,
    pub size_bytes: u64,
    pub oldest_log_at: Option<UnixMillis>,
    /// Records lost since the host started, by reason.
    pub dropped: BTreeMap<String, u64>,
    /// Records left out on purpose since the host started, by reason.
    pub suppressed: BTreeMap<String, u64>,
    /// The latest host processes, newest first.
    pub runs: Vec<TelemetryRun>,
}

/// One host process.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryRun {
    pub id: i64,
    pub started_at: UnixMillis,
    pub attributes: TelemetryAttributes,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryLogsRequest {
    pub from: Option<UnixMillis>,
    pub to: Option<UnixMillis>,
    /// This level and the more severe ones.
    pub level: Option<TelemetryLevel>,
    pub trace_id: Option<String>,
    pub event: Option<String>,
    /// `KEY=VALUE`, for a recorded attribute.
    pub attribute: Option<String>,
    /// Only entries with a lower `id`.
    pub before: Option<i64>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryLog {
    pub id: i64,
    pub run_id: i64,
    pub logged_at: UnixMillis,
    pub level: TelemetryLevel,
    pub event: String,
    pub target: String,
    pub body: String,
    pub trace_id: Option<String>,
    pub span_id: Option<String>,
    pub attributes: TelemetryAttributes,
}

/// Newest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryLogsResponse {
    pub logs: Vec<TelemetryLog>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryTracesRequest {
    pub from: Option<UnixMillis>,
    pub to: Option<UnixMillis>,
    /// Part of the root span's name.
    pub name: Option<String>,
    pub errors_only: Option<bool>,
    pub min_duration_ms: Option<u64>,
    /// Only entries with a lower `id`.
    pub before: Option<i64>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetrySpan {
    pub id: i64,
    pub run_id: i64,
    pub trace_id: String,
    pub span_id: String,
    pub parent_span_id: Option<String>,
    pub name: String,
    /// `internal`, `server` or `client`.
    pub kind: String,
    pub target: String,
    pub started_at: UnixMillis,
    pub duration_us: u64,
    /// `unset`, `ok` or `error`.
    pub status: String,
    pub attributes: TelemetryAttributes,
}

/// The local root span of each trace, newest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryTracesResponse {
    pub traces: Vec<TelemetrySpan>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryTraceRequest {
    pub trace_id: String,
}

/// Everything stored under one trace ID, oldest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryTraceResponse {
    pub trace_id: String,
    pub spans: Vec<TelemetrySpan>,
    pub logs: Vec<TelemetryLog>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryMetricsRequest {
    pub name: Option<String>,
    pub from: Option<UnixMillis>,
    pub to: Option<UnixMillis>,
    /// Adds each series' points to its totals.
    pub points: Option<bool>,
    /// The most points returned, over all series; the newest are kept.
    pub limit: Option<u32>,
}

/// What one series gained in one export interval.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryPoint {
    pub started_at: UnixMillis,
    pub ended_at: UnixMillis,
    pub count: u64,
    pub sum: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub buckets: Option<Vec<u64>>,
}

/// One series of one host process, totalled over the window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetrySeries {
    pub run_id: i64,
    pub name: String,
    pub unit: String,
    /// `sum` or `histogram`.
    pub kind: String,
    pub attributes: TelemetryAttributes,
    /// Measurements of a histogram; for a sum, the same as `sum`.
    pub count: u64,
    pub sum: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// The upper bounds of a histogram's buckets; one more bucket follows.
    pub bounds: Option<Vec<f64>>,
    pub buckets: Option<Vec<u64>>,
    pub points: Option<Vec<TelemetryPoint>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryMetricsResponse {
    pub series: Vec<TelemetrySeries>,
    /// Older points were left out; the totals still count them.
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryLevelRequest {
    pub level: TelemetryLevel,
    /// How long it lasts; 15 when absent.
    pub minutes: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryLevelResponse {
    pub level: TelemetryLevel,
    pub level_expires_at: Option<UnixMillis>,
}
