//! The host's scheduled jobs: their schedules and what each run did. No text
//! here carries a token, credential, account, address or broker message.
use serde::{Deserialize, Serialize};

use crate::UnixMillis;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum JobId {
    OrderTracking,
    TokenRefresh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum JobTrigger {
    Scheduled,
    Manual,
    /// An order read made for a request. Only one that failed is recorded.
    OnDemand,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum JobOutcome {
    Succeeded,
    Failed,
    /// There was nothing to do.
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct JobStep {
    pub at: UnixMillis,
    pub error: bool,
    pub message: String,
}

/// One run, or consecutive scheduled or on-demand runs that did the same.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct JobRun {
    pub id: i64,
    pub trigger: JobTrigger,
    pub outcome: JobOutcome,
    pub summary: String,
    /// When the first run of this entry started.
    pub started_at: UnixMillis,
    /// When the latest one started.
    pub last_started_at: UnixMillis,
    /// How many runs this entry stands for.
    pub runs: u32,
    /// Of the latest run, as are `steps`.
    pub duration_ms: u32,
    pub steps: Vec<JobStep>,
}

/// A number the user may change, within the host's bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct JobSetting {
    pub value: u32,
    pub min: u32,
    pub max: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: JobId,
    /// Runs on its schedule. For `tokenRefresh` this is the `autoRefresh` setting.
    pub enabled: bool,
    pub running: bool,
    pub interval_seconds: JobSetting,
    /// How long before expiry `tokenRefresh` renews; null for other jobs.
    pub lead_minutes: Option<JobSetting>,
    /// Null while paused, or before the first scheduled run.
    pub next_run_at: Option<UnixMillis>,
    pub last_run: Option<JobRun>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct JobsResponse {
    pub jobs: Vec<Job>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct JobHistoryRequest {
    pub job: JobId,
}

/// Newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct JobHistoryResponse {
    pub runs: Vec<JobRun>,
}

/// Changes a job's schedule. An absent field keeps its value. A run in progress
/// is never stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct JobScheduleRequest {
    pub job: JobId,
    pub enabled: Option<bool>,
    pub interval_seconds: Option<u32>,
    pub lead_minutes: Option<u32>,
}

/// Runs a job now, whether or not it is paused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct RunJobRequest {
    pub job: JobId,
}
