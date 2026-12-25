//! Scheduled work. Each job has its own task and each run another, so a job
//! that is slow or panics holds up no other and stays on schedule.
use std::{
    future::Future,
    sync::{Arc, Weak},
    time::Duration,
};

use tokio::time::MissedTickBehavior;

use crate::{Host, orders, session};

impl Host {
    /// Starts the background jobs, which end once the host is dropped.
    pub fn start_jobs(&self) {
        let host = Arc::downgrade(&self.0);
        schedule(
            "order tracking",
            orders::TRACKING_INTERVAL,
            host.clone(),
            |inner| async move {
                // A failed read is tried again on the next run.
                let _ = Host(inner).refresh_orders().await;
            },
        );
        schedule(
            "token refresh",
            session::AUTO_REFRESH_INTERVAL,
            host,
            |inner| async move { Host(inner).refresh_if_due().await },
        );
    }
}

/// Runs `run` at once and then every `every` while `target` is alive. Runs never
/// overlap, and a late one delays those after it.
fn schedule<T, Run>(
    name: &'static str,
    every: Duration,
    target: Weak<T>,
    run: impl Fn(Arc<T>) -> Run + Send + 'static,
) where
    T: Send + Sync + 'static,
    Run: Future<Output = ()> + Send + 'static,
{
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(every);
        timer.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            timer.tick().await;
            let Some(target) = target.upgrade() else {
                break;
            };
            if tokio::spawn(run(target))
                .await
                .is_err_and(|error| error.is_panic())
            {
                eprintln!("The {name} job panicked. It will run again.");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use tokio::time::{Instant, sleep};

    use super::*;

    const EVERY: Duration = Duration::from_secs(10);

    #[tokio::test(start_paused = true)]
    async fn a_panicking_run_ends_neither_its_schedule_nor_another() {
        let (failing, steady) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        schedule(
            "failing",
            EVERY,
            Arc::downgrade(&failing),
            |runs| async move {
                runs.fetch_add(1, Ordering::SeqCst);
                panic!("this run fails on purpose");
            },
        );
        schedule(
            "steady",
            EVERY,
            Arc::downgrade(&steady),
            |runs| async move {
                runs.fetch_add(1, Ordering::SeqCst);
            },
        );
        sleep(EVERY * 2 + Duration::from_secs(1)).await;
        assert_eq!(failing.load(Ordering::SeqCst), 3);
        assert_eq!(steady.load(Ordering::SeqCst), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn slow_runs_neither_overlap_nor_catch_up_and_stop_with_their_target() {
        let starts = Arc::new(std::sync::Mutex::new(Vec::new()));
        let weak = Arc::downgrade(&starts);
        let began = Instant::now();
        schedule("slow", EVERY, weak.clone(), move |starts| async move {
            starts.lock().unwrap().push(began.elapsed().as_secs());
            sleep(Duration::from_secs(25)).await;
        });
        sleep(Duration::from_secs(61)).await;
        // Each run starts as the one before it ends, and no tick is made up.
        assert_eq!(*starts.lock().unwrap(), [0, 25, 50]);
        drop(starts);
        sleep(EVERY * 10).await;
        assert_eq!(weak.strong_count(), 0);
    }
}
