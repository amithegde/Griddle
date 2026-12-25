//! What the user may change about each job, what its runs did, and the routes
//! for both.
use std::{ops::RangeInclusive, time::Duration};

use axum::{Json, extract::State};
use griddle_api::{self as api, JobId, JobTrigger};
use rusqlite::{OptionalExtension, params};

use crate::{
    Body, Failure, Host, Params, Result,
    jobs::{self, Claim, Timing},
    now, orders,
    session::AUTO_REFRESH,
    storage::{Store, decode, json},
};

/// In the order they are listed; `Inner::jobs` holds a slot for each.
pub(crate) const JOBS: [JobId; 2] = [JobId::OrderTracking, JobId::TokenRefresh];

/// Entries kept of each job's history.
const HISTORY_ENTRIES: u32 = 200;

/// Faster order reads are refused anyway.
const TRACKING_SECONDS: RangeInclusive<u32> = orders::TRACKING_INTERVAL.as_secs() as u32..=900;
const TRACKING_PAUSED: &str = "orderTracking.paused";
const TRACKING_INTERVAL: &str = "orderTracking.intervalSeconds";

const CHECK_SECONDS: RangeInclusive<u32> = 15..=120;
const CHECK_DEFAULT: u32 = 30;
const CHECK_INTERVAL: &str = "tokenRefresh.intervalSeconds";
/// Below the 30 minutes an access token lasts.
const LEAD_MINUTES: RangeInclusive<u32> = 3..=25;
const LEAD_DEFAULT: u32 = 5;
const LEAD: &str = "tokenRefresh.leadMinutes";

/// Even the longest wait between checks leaves a minute to renew in, so no
/// allowed schedule lets the token expire unnoticed.
const _: () = assert!(*LEAD_MINUTES.start() * 60 >= *CHECK_SECONDS.end() + 60);

struct Config {
    enabled: bool,
    interval_seconds: u32,
    lead_minutes: Option<u32>,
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
                move |inner| Host(inner).timing(job),
                move |inner| Host(inner).run_job(job, JobTrigger::Scheduled),
            );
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
                lead_minutes: None,
            },
            JobId::TokenRefresh => Config {
                enabled: db.flag(AUTO_REFRESH)?,
                interval_seconds: number(db, CHECK_INTERVAL, CHECK_DEFAULT, &CHECK_SECONDS)?,
                lead_minutes: Some(self.lead_minutes()?),
            },
        })
    }

    /// How long before expiry the token is renewed, when that is on.
    pub(crate) fn lead_minutes(&self) -> Result<u32> {
        number(&self.0.db, LEAD, LEAD_DEFAULT, &LEAD_MINUTES)
    }

    /// Unreadable settings leave a job as it is out of the box.
    fn timing(&self, job: JobId) -> Timing {
        self.config(job).map_or_else(
            |_| {
                let (enabled, seconds) = match job {
                    JobId::OrderTracking => (true, *TRACKING_SECONDS.start()),
                    JobId::TokenRefresh => (false, CHECK_DEFAULT),
                };
                Timing {
                    enabled,
                    every: Duration::from_secs(seconds.into()),
                }
            },
            |config| config.timing(),
        )
    }

    /// Has a job's schedule take up a changed setting.
    pub(crate) fn reschedule(&self, job: JobId) {
        self.slot(job).reschedule();
    }

    /// One run of `job`, recorded.
    async fn run_job(self, job: JobId, trigger: JobTrigger) {
        let host = self.clone();
        let run = jobs::perform(name(job), trigger, move |log| async move {
            match job {
                JobId::OrderTracking => host.track_orders(&log).await,
                JobId::TokenRefresh => host.refresh_token(trigger, &log).await,
            }
        })
        .await;
        if let Some(run) = run {
            self.save(job, &run);
        }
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
            eprintln!("A job's history could not be saved.");
        }
    }

    fn run_now(&self, job: JobId) -> Option<()> {
        let claim: Claim = self.slot(job).claim()?;
        jobs::start(claim, self.clone().run_job(job, JobTrigger::Manual));
        Some(())
    }

    fn job(&self, id: JobId) -> Result<api::Job> {
        let config = self.config(id)?;
        let slot = self.slot(id);
        let setting = |value, bounds: &RangeInclusive<u32>| api::JobSetting {
            value,
            min: *bounds.start(),
            max: *bounds.end(),
        };
        Ok(api::Job {
            id,
            enabled: config.enabled,
            running: slot.running(),
            interval_seconds: setting(
                config.interval_seconds,
                match id {
                    JobId::OrderTracking => &TRACKING_SECONDS,
                    JobId::TokenRefresh => &CHECK_SECONDS,
                },
            ),
            lead_minutes: config
                .lead_minutes
                .map(|value| setting(value, &LEAD_MINUTES)),
            next_run_at: slot
                .next_run_in(config.timing())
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
        let job = change.job;
        let mut settings = Vec::new();
        if let Some(enabled) = change.enabled {
            settings.push(match job {
                JobId::OrderTracking => (TRACKING_PAUSED, i64::from(!enabled)),
                JobId::TokenRefresh => (AUTO_REFRESH, i64::from(enabled)),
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
                    CHECK_INTERVAL,
                    CHECK_SECONDS,
                    "Token refresh checks every 15 to 120 seconds",
                ),
            };
            if !bounds.contains(&seconds) {
                return Err(Failure::invalid(refusal));
            }
            settings.push((setting, seconds.into()));
        }
        if let Some(minutes) = change.lead_minutes {
            if job != JobId::TokenRefresh {
                return Err(Failure::invalid("This job has no lead time"));
            }
            if !LEAD_MINUTES.contains(&minutes) {
                return Err(Failure::invalid(
                    "Token refresh renews 3 to 25 minutes before expiry",
                ));
            }
            settings.push((LEAD, minutes.into()));
        }
        self.0.db.save_settings(&settings)?;
        self.reschedule(job);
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
        if let Some((id, body)) = latest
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
            return Ok(());
        }
        tx.execute(
            "INSERT INTO job_runs(job, body) VALUES(?1, ?2)",
            params![name(job), json(run)?],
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
                Ok(api::JobRun {
                    id,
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
        runs: history(&host.0.db, query.job, HISTORY_ENTRIES)?,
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
    host.run_now(request.job)
        .ok_or_else(|| Failure::conflict("The job is already running"))?;
    host.jobs()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(trigger: JobTrigger, at: i64, message: &str) -> api::JobRun {
        api::JobRun {
            id: 0,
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
        assert_eq!(entries(&db, JobId::TokenRefresh)[0].runs, 8);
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
        failed.outcome = api::JobOutcome::Failed;
        let mut error = failed.clone();
        error.steps[0].error = true;
        let mut summary = error.clone();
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
