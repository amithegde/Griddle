//! What the user may change about each job, what its runs did, and the routes
//! for both.
use std::{ops::RangeInclusive, time::Duration};

use axum::{Json, extract::State};
use griddle_api::{self as api, JobId, JobTrigger};
use rusqlite::{OptionalExtension, params};

use crate::{
    Body, Failure, Host, Params, Result, capture,
    jobs::{self, Claim, Timing},
    now, orders,
    session::AUTO_REFRESH,
    storage::{Store, decode, json},
};

/// In the order they are listed; `Inner::jobs` holds a slot for each.
pub(crate) const JOBS: [JobId; 4] = [
    JobId::OrderTracking,
    JobId::TokenRefresh,
    JobId::TelemetryCleanup,
    JobId::PositionPriceCapture,
];

/// Entries kept of each job's history.
const HISTORY_ENTRIES: u32 = 200;

/// Faster order reads are refused anyway.
const TRACKING_SECONDS: RangeInclusive<u32> = orders::TRACKING_INTERVAL.as_secs() as u32..=900;
const TRACKING_PAUSED: &str = "orderTracking.paused";
const TRACKING_INTERVAL: &str = "orderTracking.intervalSeconds";

/// Whole minutes, below the 30 an access token lasts.
const REFRESH_SECONDS: RangeInclusive<u32> = 300..=1_500;
/// Databases may also hold `tokenRefresh.intervalSeconds` and
/// `tokenRefresh.leadMinutes`, which meant something else and are not read.
const REFRESH_INTERVAL: &str = "tokenRefresh.everySeconds";
/// How soon a scheduled renewal that failed is tried again.
const REFRESH_RETRY: Duration = Duration::from_secs(60);
/// A token must outlast the next run by this much to be left until then.
const REFRESH_MARGIN_SECONDS: u32 = 60;

/// Whole hours.
const CLEANUP_SECONDS: RangeInclusive<u32> = 3_600..=86_400;
const CLEANUP_DEFAULT: u32 = 6 * 3_600;
const CLEANUP_PAUSED: &str = "telemetryCleanup.paused";
const CLEANUP_INTERVAL: &str = "telemetryCleanup.intervalSeconds";
const CAPTURE_PAUSED: &str = "positionPriceCapture.paused";
const CAPTURE_SECONDS: RangeInclusive<u32> = capture::SECONDS..=capture::SECONDS;

/// A token just renewed always lasts until the next run.
const _: () = assert!(*REFRESH_SECONDS.end() + REFRESH_MARGIN_SECONDS < 30 * 60);

struct Config {
    enabled: bool,
    interval_seconds: u32,
}

impl Config {
    fn timing(&self) -> Timing {
        Timing {
            enabled: self.enabled,
            every: Duration::from_secs(self.interval_seconds.into()),
        }
    }
}

/// The name a job is stored under.
fn name(job: JobId) -> &'static str {
    match job {
        JobId::OrderTracking => "orderTracking",
        JobId::TokenRefresh => "tokenRefresh",
        JobId::TelemetryCleanup => "telemetryCleanup",
        JobId::PositionPriceCapture => capture::KIND,
    }
}

pub(crate) fn job_names() -> [(&'static str, &'static str); JOBS.len()] {
    JOBS.map(|job| {
        (
            name(job),
            match job {
                JobId::OrderTracking => "Order tracking",
                JobId::TokenRefresh => "Token refresh",
                JobId::TelemetryCleanup => "Telemetry cleanup",
                JobId::PositionPriceCapture => capture::NAME,
            },
        )
    })
}

fn resolve(db: &Store, key: &api::JobKey) -> Result<JobId> {
    match key {
        api::JobKey::Kind(kind) => Ok(*kind),
        api::JobKey::Id(id) => db.read(|db| {
            let kind: Option<String> = db
                .query_row("SELECT kind FROM job_identities WHERE id=?1", [id], |row| {
                    row.get(0)
                })
                .optional()?;
            JOBS.into_iter()
                .find(|job| Some(name(*job)) == kind.as_deref())
                .ok_or_else(|| Failure::missing("Job not found"))
        }),
    }
}

/// A stored number, held to today's bounds.
fn number(db: &Store, setting: &str, default: u32, bounds: &RangeInclusive<u32>) -> Result<u32> {
    Ok(db.setting(setting)?.map_or(default, |value| {
        value.clamp((*bounds.start()).into(), (*bounds.end()).into()) as u32
    }))
}

impl Host {
    /// Starts the background jobs, which end once the host is dropped.
    pub fn start_jobs(&self) {
        for job in JOBS {
            jobs::schedule(
                self.slot(job).clone(),
                std::sync::Arc::downgrade(&self.0),
                move |inner| {
                    let host = Host(inner);
                    host.timing(job, host.waiting_for(job))
                },
                move |inner| Host(inner).run_job(job, JobTrigger::Scheduled),
            );
        }
    }

    /// Restores the capture cadence and exposes an interrupted run after restart.
    pub(crate) fn restore_capture(&self) {
        let job = JobId::PositionPriceCapture;
        match capture::recover(&self.0.db) {
            Ok((started, run)) => {
                if let Some(started) = started {
                    let elapsed = now().saturating_sub(started).max(0) as u64;
                    if elapsed < u64::from(capture::SECONDS) * 1_000 {
                        self.slot(job).restore_start(Duration::from_millis(elapsed));
                    }
                }
                if let Some(run) = run {
                    self.save(job, &run);
                }
            }
            Err(_) => tracing::warn!(
                name: "job.history_unsaved", { "griddle.job.name" = capture::KIND },
                "Position price capture could not recover its pending run"
            ),
        }
    }

    fn slot(&self, job: JobId) -> &std::sync::Arc<jobs::Slot> {
        &self.0.jobs[job as usize]
    }

    fn config(&self, job: JobId) -> Result<Config> {
        let db = &self.0.db;
        Ok(match job {
            JobId::OrderTracking => Config {
                enabled: !db.flag(TRACKING_PAUSED)?,
                interval_seconds: number(
                    db,
                    TRACKING_INTERVAL,
                    *TRACKING_SECONDS.start(),
                    &TRACKING_SECONDS,
                )?,
            },
            JobId::TokenRefresh => Config {
                enabled: db.flag(AUTO_REFRESH)?,
                interval_seconds: self.refresh_seconds()?,
            },
            JobId::TelemetryCleanup => Config {
                enabled: !db.flag(CLEANUP_PAUSED)?,
                interval_seconds: number(db, CLEANUP_INTERVAL, CLEANUP_DEFAULT, &CLEANUP_SECONDS)?,
            },
            JobId::PositionPriceCapture => Config {
                enabled: !db.flag(CAPTURE_PAUSED)?,
                interval_seconds: capture::SECONDS,
            },
        })
    }

    /// How often the token is renewed, when that is on.
    pub(crate) fn refresh_seconds(&self) -> Result<u32> {
        let (db, bounds) = (&self.0.db, &REFRESH_SECONDS);
        number(db, REFRESH_INTERVAL, *bounds.end(), bounds)
    }

    /// A token with less than this left is not left until the next run.
    pub(crate) fn refresh_margin(&self) -> Result<Duration> {
        let seconds = self.refresh_seconds()? + REFRESH_MARGIN_SECONDS;
        Ok(Duration::from_secs(seconds.into()))
    }

    /// What `job` cannot run on its schedule without.
    fn waiting_for(&self, job: JobId) -> Option<api::JobNeed> {
        match job {
            JobId::OrderTracking | JobId::TelemetryCleanup => None,
            JobId::TokenRefresh => self.session().renewal_need(),
            JobId::PositionPriceCapture => {
                (!self.session().store.has_grant()).then_some(api::JobNeed::Connection)
            }
        }
    }

    /// Unreadable settings leave a job as it is out of the box.
    fn timing(&self, job: JobId, waiting_for: Option<api::JobNeed>) -> Timing {
        let mut timing = self.config(job).map_or_else(
            |_| {
                let (enabled, seconds) = match job {
                    JobId::OrderTracking => (true, *TRACKING_SECONDS.start()),
                    JobId::TokenRefresh => (false, *REFRESH_SECONDS.end()),
                    JobId::TelemetryCleanup => (true, CLEANUP_DEFAULT),
                    JobId::PositionPriceCapture => (true, capture::SECONDS),
                };
                Timing {
                    enabled,
                    every: Duration::from_secs(seconds.into()),
                }
            },
            |config| config.timing(),
        );
        timing.enabled &= waiting_for.is_none();
        if job == JobId::TokenRefresh && self.slot(job).unfinished() {
            timing.every = REFRESH_RETRY;
        }
        timing
    }

    /// Has the token refresh look at the token now: it, the app credentials or
    /// the setting changed, and access may end before the run that was next.
    pub(crate) fn refresh_soon(&self) {
        self.slot(JobId::TokenRefresh).run_soon();
    }

    /// One run of `job`, recorded.
    async fn run_job(self, job: JobId, trigger: JobTrigger) {
        if job == JobId::PositionPriceCapture {
            self.run_capture(trigger).await;
            return;
        }
        let host = self.clone();
        let run = jobs::perform(name(job), self.slot(job), trigger, move |log| async move {
            match job {
                JobId::OrderTracking => host.track_orders(&log).await,
                JobId::TokenRefresh => host.refresh_token(trigger, &log).await,
                JobId::TelemetryCleanup => host.clean_telemetry().await,
                JobId::PositionPriceCapture => unreachable!("capture has an eligibility check"),
            }
        })
        .await;
        if let Some(run) = run {
            self.save(job, &run);
        }
    }

    async fn run_capture(&self, trigger: JobTrigger) {
        let job = JobId::PositionPriceCapture;
        let at = now();
        let prepared = self.prepare_capture().await;
        let wait = prepared.as_ref().err().and_then(|block| block.need());
        self.set_capture_wait(wait);
        // A calendar check outside the capture window creates neither a queue
        // claim nor a scheduled run. A manual attempt explains its refusal.
        if trigger == JobTrigger::Scheduled && wait.is_some() {
            return;
        }
        if trigger == JobTrigger::Scheduled
            && matches!(
                prepared,
                Err(capture::Block::Inventory(_) | capture::Block::Replaced)
            )
        {
            return;
        }
        let host = self.clone();
        if let Some(run) = jobs::perform(
            capture::KIND,
            self.slot(job),
            trigger,
            move |log| async move {
                match prepared {
                    Ok(work) => host.capture_prices(work, trigger, at, &log).await,
                    Err(block) => block.report(&log),
                }
            },
        )
        .await
        {
            self.save(job, &run);
            if run.outcome != api::JobOutcome::Succeeded
                && capture::finish(&self.0.db, &run.run_id).is_err()
            {
                tracing::warn!(name: "job.history_unsaved", { "griddle.job.name" = capture::KIND },
                    "Position price capture could not clear its claim");
            }
        }
    }

    fn set_capture_wait(&self, need: Option<api::JobNeed>) {
        let mut wait = self
            .0
            .capture_wait
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *wait = need
            .filter(|need| *need != api::JobNeed::Connection)
            .map(|need| (need, now() + i64::from(capture::SECONDS) * 1_000));
    }

    pub(crate) fn capture_connection_changed(&self) {
        self.set_capture_wait(None);
        self.slot(JobId::PositionPriceCapture).reschedule();
    }

    /// Records an order read made for a request if it failed, or if it is the
    /// first to succeed since a failure, so that the job's last result does not
    /// stay failed. The write has a thread to itself, so the request does not
    /// wait for it.
    pub(crate) fn record_on_demand(&self, run: api::JobRun) {
        let recovered = || {
            run.outcome == api::JobOutcome::Succeeded
                && history(&self.0.db, JobId::OrderTracking, 1).is_ok_and(|latest| {
                    latest
                        .first()
                        .is_some_and(|last| last.outcome == api::JobOutcome::Failed)
                })
        };
        if run.outcome != api::JobOutcome::Failed && !recovered() {
            return;
        }
        let host = self.clone();
        tokio::task::spawn_blocking(move || host.save(JobId::OrderTracking, &run));
    }

    fn save(&self, job: JobId, run: &api::JobRun) {
        // The work is done whether or not it can be written down.
        if record(&self.0.db, job, run).is_err() {
            tracing::warn!(
                name: "job.history_unsaved",
                { "griddle.job.name" = name(job) },
                "A job's history could not be saved"
            );
        }
    }

    fn run_now(&self, job: JobId) -> Option<()> {
        let claim: Claim = self.slot(job).claim()?;
        jobs::start(claim, self.clone().run_job(job, JobTrigger::Manual));
        Some(())
    }

    fn job(&self, id: JobId) -> Result<api::Job> {
        let (job_id, display_name) = self.0.db.read(|db| {
            Ok(db.query_row(
                "SELECT id,name FROM job_identities WHERE kind=?1",
                [name(id)],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?)
        })?;
        let config = self.config(id)?;
        let slot = self.slot(id);
        let mut waiting_for = self.waiting_for(id);
        if waiting_for.is_none() && id == JobId::PositionPriceCapture {
            waiting_for = self
                .0
                .capture_wait
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .filter(|(_, until)| now() < *until)
                .map(|(need, _)| need);
        }
        let setting = |value, bounds: &RangeInclusive<u32>| api::JobSetting {
            value,
            min: *bounds.start(),
            max: *bounds.end(),
        };
        Ok(api::Job {
            id,
            job_id,
            name: display_name,
            enabled: config.enabled,
            running: slot.running(),
            interval_seconds: setting(
                config.interval_seconds,
                match id {
                    JobId::OrderTracking => &TRACKING_SECONDS,
                    JobId::TokenRefresh => &REFRESH_SECONDS,
                    JobId::TelemetryCleanup => &CLEANUP_SECONDS,
                    JobId::PositionPriceCapture => &CAPTURE_SECONDS,
                },
            ),
            waiting_for,
            next_run_at: slot
                .next_run_in(self.timing(id, waiting_for))
                .map(|wait| now() + wait.as_millis() as i64),
            last_run: history(&self.0.db, id, 1)?.pop(),
        })
    }

    fn jobs(&self) -> Result<Json<api::JobsResponse>> {
        Ok(Json(api::JobsResponse {
            jobs: JOBS
                .map(|job| self.job(job))
                .into_iter()
                .collect::<Result<_>>()?,
        }))
    }

    /// Saves the whole change, or refuses it.
    fn change_schedule(&self, change: api::JobScheduleRequest) -> Result<()> {
        let job = resolve(&self.0.db, &change.job)?;
        let mut settings = Vec::new();
        if let Some(enabled) = change.enabled {
            settings.push(match job {
                JobId::OrderTracking => (TRACKING_PAUSED, i64::from(!enabled)),
                JobId::TokenRefresh => (AUTO_REFRESH, i64::from(enabled)),
                JobId::TelemetryCleanup => (CLEANUP_PAUSED, i64::from(!enabled)),
                JobId::PositionPriceCapture => (CAPTURE_PAUSED, i64::from(!enabled)),
            });
        }
        if let Some(seconds) = change.interval_seconds {
            let (setting, bounds, refusal) = match job {
                JobId::OrderTracking => (
                    TRACKING_INTERVAL,
                    TRACKING_SECONDS,
                    "Order tracking runs every 15 to 900 seconds",
                ),
                JobId::TokenRefresh => (
                    REFRESH_INTERVAL,
                    REFRESH_SECONDS,
                    "Token refresh runs every 5 to 25 whole minutes",
                ),
                JobId::TelemetryCleanup => (
                    CLEANUP_INTERVAL,
                    CLEANUP_SECONDS,
                    "Telemetry cleanup runs every 1 to 24 whole hours",
                ),
                JobId::PositionPriceCapture => (
                    CAPTURE_PAUSED,
                    CAPTURE_SECONDS,
                    "Position price capture runs every 3 minutes",
                ),
            };
            // The unit the interval is typed in.
            let unit = match job {
                JobId::OrderTracking => 1,
                JobId::TokenRefresh => 60,
                JobId::TelemetryCleanup => 3_600,
                JobId::PositionPriceCapture => 60,
            };
            if !bounds.contains(&seconds) || seconds % unit != 0 {
                return Err(Failure::invalid(refusal));
            }
            if job != JobId::PositionPriceCapture {
                settings.push((setting, seconds.into()));
            }
        }
        self.0.db.save_settings(&settings)?;
        match job {
            JobId::OrderTracking | JobId::TelemetryCleanup | JobId::PositionPriceCapture => {
                self.slot(job).reschedule()
            }
            JobId::TokenRefresh => self.refresh_soon(),
        }
        Ok(())
    }
}

/// Adds `run` to the job's history. A scheduled or on-demand run that did
/// exactly what the one before it did joins that entry, so that routine runs
/// push nothing out.
fn record(db: &Store, job: JobId, run: &api::JobRun) -> Result<()> {
    db.write(|tx| {
        let latest = tx
            .query_row(
                "SELECT id, body FROM job_runs WHERE job=?1 ORDER BY id DESC LIMIT 1",
                [name(job)],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?;
        let entry_id = if let Some((id, body)) = latest
            && let Ok(mut entry) = decode::<api::JobRun>(&body)
            && repeats(&entry, run)
        {
            entry.runs = entry.runs.saturating_add(1);
            entry.last_started_at = run.started_at;
            entry.duration_ms = run.duration_ms;
            entry.steps.clone_from(&run.steps);
            tx.execute(
                "UPDATE job_runs SET body=?2 WHERE id=?1",
                params![id, json(&entry)?],
            )?;
            id
        } else {
            tx.execute(
                "INSERT INTO job_runs(job, body) VALUES(?1, ?2)",
                params![name(job), json(run)?],
            )?;
            tx.last_insert_rowid()
        };
        tx.execute(
            "INSERT INTO job_run_identities(entry,id) VALUES(?1,?2)",
            params![entry_id, run.run_id],
        )?;
        tx.execute(
            "DELETE FROM job_run_identities WHERE entry=?1 AND sequence NOT IN
             (SELECT sequence FROM job_run_identities WHERE entry=?1 ORDER BY sequence DESC LIMIT ?2)",
            params![entry_id, HISTORY_ENTRIES],
        )?;
        tx.execute(
            "DELETE FROM job_runs WHERE job=?1 AND id NOT IN
             (SELECT id FROM job_runs WHERE job=?1 ORDER BY id DESC LIMIT ?2)",
            params![name(job), HISTORY_ENTRIES],
        )?;
        Ok(())
    })
}

/// Whether two runs no one asked for by hand differ only in when they happened.
fn repeats(entry: &api::JobRun, run: &api::JobRun) -> bool {
    let did = |run: &api::JobRun| {
        run.steps
            .iter()
            .map(|step| (step.error, step.message.clone()))
            .collect::<Vec<_>>()
    };
    run.trigger != JobTrigger::Manual
        && entry.trigger == run.trigger
        && entry.outcome == run.outcome
        && entry.summary == run.summary
        && did(entry) == did(run)
}

/// The job's latest `limit` entries, newest first.
fn history(db: &Store, job: JobId, limit: u32) -> Result<Vec<api::JobRun>> {
    db.read(|db| {
        let mut query =
            db.prepare("SELECT id, body FROM job_runs WHERE job=?1 ORDER BY id DESC LIMIT ?2")?;
        query
            .query_map(params![name(job), limit], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?
            .map(|row| {
                let (id, body) = row?;
                let mut identities = db.prepare(
                    "SELECT id FROM job_run_identities WHERE entry=?1 ORDER BY sequence DESC",
                )?;
                let run_ids = identities
                    .query_map([id], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(api::JobRun {
                    id,
                    run_id: run_ids.first().cloned().ok_or_else(Failure::internal)?,
                    run_ids,
                    ..decode(&body)?
                })
            })
            .collect()
    })
}

pub(crate) async fn list(State(host): State<Host>) -> Result<Json<api::JobsResponse>> {
    host.jobs()
}

pub(crate) async fn runs(
    State(host): State<Host>,
    Params(query): Params<api::JobHistoryRequest>,
) -> Result<Json<api::JobHistoryResponse>> {
    Ok(Json(api::JobHistoryResponse {
        runs: history(
            &host.0.db,
            resolve(&host.0.db, &query.job)?,
            HISTORY_ENTRIES,
        )?,
    }))
}

pub(crate) async fn change_schedule(
    State(host): State<Host>,
    Body(request): Body<api::JobScheduleRequest>,
) -> Result<Json<api::JobsResponse>> {
    host.change_schedule(request)?;
    host.jobs()
}

/// Answers once the run has started.
pub(crate) async fn run(
    State(host): State<Host>,
    Body(request): Body<api::RunJobRequest>,
) -> Result<Json<api::JobsResponse>> {
    host.run_now(resolve(&host.0.db, &request.job)?)
        .ok_or_else(|| Failure::conflict("The job is already running"))?;
    host.jobs()
}

pub(crate) async fn rename(
    State(host): State<Host>,
    Body(request): Body<api::RenameJobRequest>,
) -> Result<Json<api::JobsResponse>> {
    let job = resolve(&host.0.db, &request.job)?;
    let display_name = crate::trades::name(&request.name)?;
    host.0.db.write(|tx| {
        tx.execute(
            "UPDATE job_identities SET name=?2 WHERE kind=?1",
            params![name(job), display_name],
        )?;
        Ok(())
    })?;
    host.jobs()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(trigger: JobTrigger, at: i64, message: &str) -> api::JobRun {
        api::JobRun {
            id: 0,
            run_id: crate::trades::id("run"),
            run_ids: Vec::new(),
            trigger,
            outcome: api::JobOutcome::Succeeded,
            summary: "Checked".into(),
            started_at: at,
            last_started_at: at,
            runs: 1,
            duration_ms: at as u32,
            steps: vec![api::JobStep {
                at,
                error: false,
                message: message.into(),
            }],
        }
    }

    fn entries(db: &Store, job: JobId) -> Vec<api::JobRun> {
        history(db, job, HISTORY_ENTRIES).unwrap()
    }

    fn store() -> (tempfile::TempDir, Store) {
        let directory = tempfile::tempdir().unwrap();
        let db = Store::open(directory.path()).unwrap();
        (directory, db)
    }

    #[test]
    fn repeated_scheduled_runs_collapse_and_manual_ones_never_do() {
        use JobTrigger::{Manual, Scheduled};
        let (_directory, db) = store();
        let job = JobId::OrderTracking;
        for (trigger, at, message) in [
            (Scheduled, 1, "one"),
            (Scheduled, 2, "one"),
            (Scheduled, 3, "one"),
            (Scheduled, 4, "two"),
            (Manual, 5, "two"),
            (Manual, 6, "two"),
            (Scheduled, 7, "two"),
            (Scheduled, 8, "two"),
        ] {
            record(&db, job, &run(trigger, at, message)).unwrap();
            // Another job's runs come between without parting these.
            record(&db, JobId::TokenRefresh, &run(Scheduled, at, "other")).unwrap();
        }
        let spans: Vec<_> = entries(&db, job)
            .iter()
            .map(|run| {
                (
                    run.trigger,
                    run.started_at,
                    run.last_started_at,
                    run.runs,
                    run.duration_ms,
                    run.steps[0].at,
                )
            })
            .collect();
        assert_eq!(
            spans,
            [
                (Scheduled, 7, 8, 2, 8, 8),
                (Manual, 6, 6, 1, 6, 6),
                (Manual, 5, 5, 1, 5, 5),
                (Scheduled, 4, 4, 1, 4, 4),
                (Scheduled, 1, 3, 3, 3, 3),
            ]
        );
        assert_eq!(entries(&db, JobId::TokenRefresh).len(), 1);
        let grouped = &entries(&db, JobId::TokenRefresh)[0];
        assert_eq!(grouped.runs, 8);
        assert_eq!(grouped.run_ids.len(), 8);
        assert_eq!(grouped.run_ids.first(), Some(&grouped.run_id));
        assert!(grouped.run_ids.iter().all(|id| id.starts_with("run_")));
    }

    #[test]
    fn on_demand_runs_collapse_only_with_each_other() {
        use JobTrigger::{OnDemand, Scheduled};
        let (_directory, db) = store();
        let job = JobId::OrderTracking;
        for (trigger, at) in [(Scheduled, 1), (OnDemand, 2), (OnDemand, 3), (Scheduled, 4)] {
            record(&db, job, &run(trigger, at, "failed")).unwrap();
        }
        let spans: Vec<_> = entries(&db, job)
            .iter()
            .map(|run| (run.trigger, run.started_at, run.runs))
            .collect();
        assert_eq!(
            spans,
            [(Scheduled, 4, 1), (OnDemand, 2, 2), (Scheduled, 1, 1)]
        );
    }

    #[test]
    fn a_different_outcome_or_step_kind_starts_an_entry() {
        let (_directory, db) = store();
        let job = JobId::TokenRefresh;
        let first = run(JobTrigger::Scheduled, 1, "one");
        let mut failed = first.clone();
        failed.run_id = crate::trades::id("run");
        failed.outcome = api::JobOutcome::Failed;
        let mut error = failed.clone();
        error.run_id = crate::trades::id("run");
        error.steps[0].error = true;
        let mut summary = error.clone();
        summary.run_id = crate::trades::id("run");
        summary.summary = "Refused".into();
        for run in [&first, &failed, &error, &summary] {
            record(&db, job, run).unwrap();
        }
        assert_eq!(entries(&db, job).len(), 4);
    }

    #[test]
    fn each_job_keeps_its_latest_entries() {
        let (_directory, db) = store();
        record(
            &db,
            JobId::TokenRefresh,
            &run(JobTrigger::Manual, 0, "kept"),
        )
        .unwrap();
        let job = JobId::OrderTracking;
        for at in 0..i64::from(HISTORY_ENTRIES) + 5 {
            record(&db, job, &run(JobTrigger::Manual, at, "again")).unwrap();
        }
        let kept = entries(&db, job);
        assert_eq!(kept.len(), HISTORY_ENTRIES as usize);
        assert_eq!(kept[0].started_at, i64::from(HISTORY_ENTRIES) + 4);
        assert_eq!(kept.last().unwrap().started_at, 5);
        assert_eq!(entries(&db, JobId::TokenRefresh).len(), 1);
    }
}
