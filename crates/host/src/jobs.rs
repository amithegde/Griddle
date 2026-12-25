//! Scheduled work. Each job has its own task and each run another, so a job
//! that is slow or panics holds up no other and stays on schedule. Runs of one
//! job share its slot, so a manual run and a scheduled one never overlap.
use std::{
    future::Future,
    sync::{
        Arc, Mutex, PoisonError, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use chrono_tz::America::New_York;
use griddle_api as api;
use griddle_schwab as broker;
use tokio::{
    sync::{Notify, OwnedMutexGuard},
    time::{Instant, sleep_until},
};

use crate::now;

/// Added to each interval, so that a run finds what the one before it did a
/// whole interval old. Order reads are refused any sooner.
const LEEWAY: Duration = Duration::from_millis(100);

/// When a job runs, as last configured.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Timing {
    pub enabled: bool,
    pub every: Duration,
}

/// What the runs of one job share.
#[derive(Default)]
pub(crate) struct Slot {
    /// Held for the whole of a run.
    lock: Arc<tokio::sync::Mutex<()>>,
    running: AtomicBool,
    changed: Notify,
    /// When the latest scheduled run started.
    started: Mutex<Option<Instant>>,
}

/// The right to run a job, until dropped.
pub(crate) struct Claim {
    slot: Arc<Slot>,
    _lock: OwnedMutexGuard<()>,
}

impl Claim {
    fn new(slot: &Arc<Slot>, lock: OwnedMutexGuard<()>) -> Self {
        slot.running.store(true, Ordering::SeqCst);
        Self {
            slot: slot.clone(),
            _lock: lock,
        }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.slot.running.store(false, Ordering::SeqCst);
    }
}

impl Slot {
    /// Has the schedule read its timing again.
    pub fn reschedule(&self) {
        self.changed.notify_one();
    }

    pub fn running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// How long until the next scheduled run, once one has started.
    pub fn next_run_in(&self, timing: Timing) -> Option<Duration> {
        let started = *self.started.lock().unwrap_or_else(PoisonError::into_inner);
        started.filter(|_| timing.enabled).map(|started| {
            (started + timing.every + LEEWAY).saturating_duration_since(Instant::now())
        })
    }

    /// Claims the job unless it is running.
    pub fn claim(self: &Arc<Self>) -> Option<Claim> {
        let lock = self.lock.clone().try_lock_owned().ok()?;
        Some(Claim::new(self, lock))
    }

    async fn wait(self: &Arc<Self>) -> Claim {
        let lock = self.lock.clone().lock_owned().await;
        Claim::new(self, lock)
    }
}

/// Runs `run` at once and then every interval while enabled, for as long as
/// `target` is alive. A late run delays those after it.
pub(crate) fn schedule<T, Run>(
    slot: Arc<Slot>,
    target: Weak<T>,
    timing: impl Fn(Arc<T>) -> Timing + Send + 'static,
    run: impl Fn(Arc<T>) -> Run + Send + 'static,
) where
    T: Send + Sync + 'static,
    Run: Future<Output = ()> + Send + 'static,
{
    tokio::spawn(async move {
        let mut last = None;
        while let Some(Timing { enabled, every }) = target.upgrade().map(&timing) {
            let now = Instant::now();
            let due = last.map_or(now, |started| started + every + LEEWAY);
            if !enabled || due > now {
                // Paused, it still wakes to notice that its target has gone.
                let wake = if enabled { due } else { now + every };
                tokio::select! {
                    () = sleep_until(wake) => {}
                    () = slot.changed.notified() => {}
                }
                continue;
            }
            let claim = slot.wait().await;
            // A manual run may have been waited for: look again.
            let Some(target) = target.upgrade() else {
                break;
            };
            if !timing(target.clone()).enabled {
                continue;
            }
            let started = Instant::now();
            last = Some(started);
            *slot.started.lock().unwrap_or_else(PoisonError::into_inner) = last;
            execute(claim, run(target)).await;
        }
    });
}

/// Runs `run` now, apart from any schedule.
pub(crate) fn start(claim: Claim, run: impl Future<Output = ()> + Send + 'static) {
    tokio::spawn(execute(claim, run));
}

async fn execute(claim: Claim, run: impl Future<Output = ()> + Send + 'static) {
    if tokio::spawn(run).await.is_err_and(|error| error.is_panic()) {
        eprintln!("A job panicked. It will run again.");
    }
    drop(claim);
}

/// The steps of a run in progress. What a run that panics had noted is kept.
///
/// Messages go to the database and the browser, so they are built from fixed
/// text, counts, times and `reason`: never from broker or credential text.
#[derive(Clone, Default)]
pub(crate) struct Log(Arc<Mutex<Vec<api::JobStep>>>);

impl Log {
    pub fn note(&self, message: impl Into<String>) {
        self.push(false, message.into());
    }

    pub fn error(&self, message: impl Into<String>) {
        self.push(true, message.into());
    }

    fn push(&self, error: bool, message: String) {
        self.steps().push(api::JobStep {
            at: now(),
            error,
            message,
        });
    }

    fn steps(&self) -> std::sync::MutexGuard<'_, Vec<api::JobStep>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A run under way: its steps, and when it started.
pub(crate) struct Attempt {
    pub log: Log,
    started_at: i64,
    timer: Instant,
}

impl Attempt {
    pub fn start() -> Self {
        Self {
            log: Log::default(),
            started_at: now(),
            timer: Instant::now(),
        }
    }

    /// The history entry for the run, now that it has ended.
    pub fn entry(self, trigger: api::JobTrigger, report: Report) -> api::JobRun {
        api::JobRun {
            id: 0,
            trigger,
            outcome: report.outcome,
            summary: report.summary,
            started_at: self.started_at,
            last_started_at: self.started_at,
            runs: 1,
            duration_ms: u32::try_from(self.timer.elapsed().as_millis()).unwrap_or(u32::MAX),
            steps: std::mem::take(&mut *self.log.steps()),
        }
    }
}

/// How a run ended. `summary` follows the same rule as a step.
#[derive(Debug)]
pub(crate) struct Report {
    outcome: api::JobOutcome,
    summary: String,
    /// The work had just been done outside the job.
    done_elsewhere: bool,
}

impl Report {
    pub fn succeeded(summary: impl Into<String>) -> Self {
        Self::new(api::JobOutcome::Succeeded, summary)
    }

    pub fn failed(summary: impl Into<String>) -> Self {
        Self::new(api::JobOutcome::Failed, summary)
    }

    /// There was nothing to do.
    pub fn skipped(summary: impl Into<String>) -> Self {
        Self::new(api::JobOutcome::Skipped, summary)
    }

    /// Skipped because the work was just done, or is being done, outside the
    /// job. A scheduled run leaves no entry: these would part the entries
    /// around them until nothing else was kept.
    pub fn done_elsewhere(summary: impl Into<String>) -> Self {
        Self {
            done_elsewhere: true,
            ..Self::skipped(summary)
        }
    }

    pub fn was_done_elsewhere(&self) -> bool {
        self.done_elsewhere
    }

    fn new(outcome: api::JobOutcome, summary: impl Into<String>) -> Self {
        Self {
            outcome,
            summary: summary.into(),
            done_elsewhere: false,
        }
    }
}

/// Does one run's work in its own task, so that a panic is recorded as a failed
/// run with the steps it got to. Returns the entry to record, if any.
pub(crate) async fn perform<F>(
    job: &str,
    trigger: api::JobTrigger,
    body: impl FnOnce(Log) -> F,
) -> Option<api::JobRun>
where
    F: Future<Output = Report> + Send + 'static,
{
    let attempt = Attempt::start();
    let report = match tokio::spawn(body(attempt.log.clone())).await {
        Ok(report) => report,
        Err(_) => {
            const STOPPED: &str = "The run stopped on an internal error";
            eprintln!("The {job} job panicked. It will run again.");
            attempt.log.error(STOPPED);
            Report::failed(STOPPED)
        }
    };
    if report.done_elsewhere && trigger == api::JobTrigger::Scheduled {
        return None;
    }
    Some(attempt.entry(trigger, report))
}

/// Why a Schwab call failed, from the kind of error alone and never its text.
pub(crate) fn reason(error: &broker::Error) -> String {
    use broker::Error;
    match error {
        Error::AuthorizationRequired => "sign-in needed".into(),
        Error::RefreshRejected => "Schwab refused to renew the access token".into(),
        Error::RateLimited => "Schwab's rate limit was reached".into(),
        Error::Timeout => "Schwab did not answer in time".into(),
        Error::Transport => "Schwab could not be reached".into(),
        Error::Http { status, .. } => format!("Schwab answered HTTP {status}"),
        Error::Malformed(_) => "Schwab's answer could not be read".into(),
        _ => "the request could not be made".into(),
    }
}

/// An instant as a person reads it: `Thu Dec 24 21:00 ET`.
pub(crate) fn eastern(at: chrono::DateTime<chrono::Utc>) -> String {
    at.with_timezone(&New_York)
        .format("%a %b %d %H:%M ET")
        .to_string()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use tokio::time::sleep;

    use super::*;

    const EVERY: Duration = Duration::from_secs(10);

    /// A job whose timing the test changes, noting when each run starts and ends.
    struct Probe {
        timing: Mutex<Timing>,
        began: Instant,
        /// Seconds since `began` at each start.
        starts: Mutex<Vec<u64>>,
        active: AtomicUsize,
        overlapped: AtomicBool,
        takes: Duration,
    }

    impl Probe {
        fn new(takes: Duration) -> Arc<Self> {
            Arc::new(Self {
                timing: Mutex::new(Timing {
                    enabled: true,
                    every: EVERY,
                }),
                began: Instant::now(),
                starts: Default::default(),
                active: Default::default(),
                overlapped: Default::default(),
                takes,
            })
        }

        async fn run(self: Arc<Self>) {
            let second = self.began.elapsed().as_secs();
            self.starts.lock().unwrap().push(second);
            if self.active.fetch_add(1, Ordering::SeqCst) > 0 {
                self.overlapped.store(true, Ordering::SeqCst);
            }
            sleep(self.takes).await;
            self.active.fetch_sub(1, Ordering::SeqCst);
        }

        fn starts(&self) -> Vec<u64> {
            self.starts.lock().unwrap().clone()
        }

        fn set(&self, slot: &Slot, enabled: bool, every: Duration) {
            *self.timing.lock().unwrap() = Timing { enabled, every };
            slot.reschedule();
        }

        fn timing(&self) -> Timing {
            *self.timing.lock().unwrap()
        }
    }

    fn begin(probe: &Arc<Probe>) -> Arc<Slot> {
        let slot = Arc::new(Slot::default());
        schedule(
            slot.clone(),
            Arc::downgrade(probe),
            |probe| probe.timing(),
            Probe::run,
        );
        slot
    }

    fn run_now(slot: &Arc<Slot>, probe: &Arc<Probe>) -> bool {
        let Some(claim) = slot.claim() else {
            return false;
        };
        start(claim, probe.clone().run());
        true
    }

    async fn at(probe: &Probe, seconds: u64) {
        sleep_until(probe.began + Duration::from_secs(seconds)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_paused_job_stops_after_its_run_and_resumes_on_request() {
        let probe = Probe::new(Duration::from_secs(3));
        let slot = begin(&probe);
        at(&probe, 1).await;
        assert!(slot.running());
        probe.set(&slot, false, EVERY);
        at(&probe, 4).await;
        // The run in progress finished; nothing follows it.
        assert!(!slot.running());
        assert_eq!(probe.active.load(Ordering::SeqCst), 0);
        assert_eq!(slot.next_run_in(probe.timing()), None);
        at(&probe, 100).await;
        assert_eq!(probe.starts(), [0]);
        probe.set(&slot, true, EVERY);
        at(&probe, 101).await;
        assert_eq!(probe.starts(), [0, 100]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_interval_counts_from_the_last_run() {
        let probe = Probe::new(Duration::ZERO);
        let slot = begin(&probe);
        at(&probe, 5).await;
        probe.set(&slot, true, Duration::from_secs(60));
        at(&probe, 30).await;
        assert_eq!(probe.starts(), [0]);
        let next = slot.next_run_in(probe.timing()).unwrap();
        assert_eq!(next.as_secs(), 30);
        at(&probe, 61).await;
        assert_eq!(probe.starts(), [0, 60]);
        // Shorter than the time already waited: due at once.
        at(&probe, 90).await;
        probe.set(&slot, true, EVERY);
        at(&probe, 91).await;
        assert_eq!(probe.starts(), [0, 60, 90]);
    }

    #[tokio::test(start_paused = true)]
    async fn manual_and_scheduled_runs_never_overlap() {
        let probe = Probe::new(Duration::from_secs(4));
        let slot = begin(&probe);
        at(&probe, 2).await;
        assert!(!run_now(&slot, &probe), "the first scheduled run is on");
        at(&probe, 8).await;
        assert!(run_now(&slot, &probe));
        assert!(slot.running());
        assert!(!run_now(&slot, &probe));
        // The run due at 10 waits for the manual one, which ends at 12.
        at(&probe, 13).await;
        assert_eq!(probe.starts(), [0, 8, 12]);
        assert!(!probe.overlapped.load(Ordering::SeqCst));
    }

    #[tokio::test(start_paused = true)]
    async fn a_paused_job_still_runs_on_request() {
        let probe = Probe::new(Duration::ZERO);
        probe.timing.lock().unwrap().enabled = false;
        let slot = begin(&probe);
        at(&probe, 1).await;
        assert_eq!(probe.starts(), [0; 0]);
        assert!(run_now(&slot, &probe));
        at(&probe, 50).await;
        assert_eq!(probe.starts(), [1]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_job_paused_while_waiting_for_a_manual_run_does_not_run() {
        let probe = Probe::new(Duration::from_secs(20));
        probe.timing.lock().unwrap().enabled = false;
        let slot = begin(&probe);
        at(&probe, 1).await;
        assert!(run_now(&slot, &probe));
        probe.set(&slot, true, EVERY);
        at(&probe, 2).await;
        probe.set(&slot, false, EVERY);
        at(&probe, 60).await;
        assert_eq!(probe.starts(), [1]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_panicking_run_ends_neither_its_schedule_nor_another() {
        let (failing, steady) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let timing = |_| Timing {
            enabled: true,
            every: EVERY,
        };
        let slot = Arc::new(Slot::default());
        schedule(
            slot.clone(),
            Arc::downgrade(&failing),
            timing,
            |runs| async move {
                runs.fetch_add(1, Ordering::SeqCst);
                panic!("this run fails on purpose");
            },
        );
        schedule(
            Default::default(),
            Arc::downgrade(&steady),
            timing,
            |runs| async move {
                runs.fetch_add(1, Ordering::SeqCst);
            },
        );
        sleep(EVERY * 2 + Duration::from_secs(1)).await;
        assert_eq!(failing.load(Ordering::SeqCst), 3);
        assert_eq!(steady.load(Ordering::SeqCst), 3);
        assert!(!slot.running());
    }

    #[tokio::test(start_paused = true)]
    async fn slow_runs_neither_overlap_nor_catch_up_and_stop_with_their_target() {
        let probe = Probe::new(Duration::from_secs(25));
        let slot = begin(&probe);
        at(&probe, 61).await;
        // Each run starts as the one before it ends, and no tick is made up.
        assert_eq!(probe.starts(), [0, 25, 50]);
        assert!(!probe.overlapped.load(Ordering::SeqCst));
        let weak = Arc::downgrade(&probe);
        drop(probe);
        sleep(EVERY * 10).await;
        assert_eq!(weak.strong_count(), 0);
        assert!(!slot.running());
    }

    #[tokio::test(start_paused = true)]
    async fn a_panicked_run_is_recorded_as_failed_with_the_steps_it_got_to() {
        let run = perform("test", api::JobTrigger::Manual, |log| async move {
            log.note("Began");
            if !log.steps().is_empty() {
                panic!("this run fails on purpose");
            }
            Report::succeeded("never")
        })
        .await
        .unwrap();
        assert_eq!(run.outcome, api::JobOutcome::Failed);
        assert_eq!(run.trigger, api::JobTrigger::Manual);
        let steps: Vec<_> = run
            .steps
            .iter()
            .map(|step| (step.error, step.message.as_str()))
            .collect();
        assert_eq!(
            steps,
            [
                (false, "Began"),
                (true, "The run stopped on an internal error")
            ]
        );
        assert_eq!(run.summary, "The run stopped on an internal error");
    }

    #[tokio::test]
    async fn only_a_manual_run_records_that_the_work_was_already_done() {
        for (trigger, recorded) in [
            (api::JobTrigger::Scheduled, false),
            (api::JobTrigger::Manual, true),
        ] {
            let run = perform("test", trigger, |_| async {
                Report::done_elsewhere("Just done")
            })
            .await;
            assert_eq!(run.is_some(), recorded);
        }
    }

    #[test]
    fn times_are_eastern() {
        let at = "2026-07-01T15:05:00Z".parse().unwrap();
        assert_eq!(eastern(at), "Wed Jul 01 11:05 ET");
    }
}
