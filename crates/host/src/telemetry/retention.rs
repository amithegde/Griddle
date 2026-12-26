//! How long telemetry is kept, and the cleanup job that deletes the rest.
//! Logs and spans stay for today and the four working days before it, metric
//! points for a month. Working days are Monday to Friday on the Eastern
//! calendar; holidays count, since the market calendar is read one day at a time.
use std::{path::Path, sync::atomic::Ordering, time::Duration};

use chrono::{DateTime, Datelike, Days, Months, NaiveDate, NaiveTime, TimeZone, Utc, Weekday};
use chrono_tz::America::New_York;
use rusqlite::{Connection, OpenFlags, params};

use super::{AVAILABLE, DATABASE, Telemetry, writer::Message};
use crate::{Host, jobs};

/// Working days kept besides today.
const WORKING_DAYS: u32 = 4;
/// Rows deleted per transaction, so the writer is never held up for long.
const BATCH: usize = 2_000;
const BUSY: Duration = Duration::from_secs(5);

#[derive(Debug, Default)]
struct Deleted {
    logs: usize,
    spans: usize,
    points: usize,
}

enum Cleanup {
    Off,
    Unavailable,
    Failed,
    Done(Deleted),
}

/// What was recorded before these is deleted: logs and spans, then metric points.
fn cutoffs(now: DateTime<Utc>) -> (i64, i64) {
    let today = now.with_timezone(&New_York).date_naive();
    let mut day = today;
    let mut counted = 0;
    while counted < WORKING_DAYS {
        day = day - Days::new(1);
        if !matches!(day.weekday(), Weekday::Sat | Weekday::Sun) {
            counted += 1;
        }
    }
    // The same day last month, or that month's last.
    let month = today - Months::new(1);
    (midnight(day), midnight(month))
}

/// The start of `day` in Eastern time, in nanoseconds.
fn midnight(day: NaiveDate) -> i64 {
    New_York
        .from_local_datetime(&day.and_time(NaiveTime::MIN))
        .earliest()
        .and_then(|time| time.timestamp_nanos_opt())
        .unwrap_or(0)
}

/// Deletes what is older than it is kept. Series and runs are removed only if
/// they are not of `current`, whose IDs the writer remembers. Once `stopping`
/// it ends after the transaction in hand, and a later run does the rest.
fn purge(
    path: &Path,
    current: i64,
    now: DateTime<Utc>,
    stopping: &dyn Fn() -> bool,
) -> rusqlite::Result<Deleted> {
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    connection.busy_timeout(BUSY)?;
    // As the writer does: a batch is not worth waiting on the disk for.
    connection.execute_batch("PRAGMA synchronous=NORMAL;")?;
    let (records, points) = cutoffs(now);
    let delete = |sql: &str, cutoff: i64| -> rusqlite::Result<usize> {
        let mut total = 0;
        while !stopping() {
            let deleted = connection.execute(sql, params![cutoff, BATCH as i64])?;
            total += deleted;
            if deleted < BATCH {
                break;
            }
        }
        Ok(total)
    };
    let deleted = Deleted {
        logs: delete(
            "DELETE FROM logs WHERE id IN
             (SELECT id FROM logs WHERE time_unix_nano < ?1 LIMIT ?2)",
            records,
        )?,
        spans: delete(
            "DELETE FROM spans WHERE id IN
             (SELECT id FROM spans WHERE start_unix_nano < ?1 LIMIT ?2)",
            records,
        )?,
        points: delete(
            "DELETE FROM metric_points WHERE rowid IN
             (SELECT rowid FROM metric_points WHERE time_unix_nano < ?1 LIMIT ?2)",
            points,
        )?,
    };
    if stopping() {
        return Ok(deleted);
    }
    connection.execute(
        "DELETE FROM metric_series WHERE run_id <> ?1
         AND NOT EXISTS (SELECT 1 FROM metric_points WHERE series_id = metric_series.id)",
        [current],
    )?;
    connection.execute(
        "DELETE FROM runs WHERE id <> ?1 AND started_unix_nano < ?2
         AND NOT EXISTS (SELECT 1 FROM metric_series WHERE run_id = runs.id)",
        params![current, points],
    )?;
    shrink(&connection, stopping)?;
    Ok(deleted)
}

/// Gives the freed pages back to the file system.
fn shrink(connection: &Connection, stopping: &dyn Fn() -> bool) -> rusqlite::Result<()> {
    let free = || connection.query_row("PRAGMA freelist_count", [], |row| row.get::<_, i64>(0));
    let mut vacuum = connection.prepare("PRAGMA incremental_vacuum(2000)")?;
    loop {
        if stopping() {
            return Ok(());
        }
        let before = free()?;
        if before == 0 {
            break;
        }
        // Each step frees one page.
        let mut rows = vacuum.query([])?;
        while rows.next()?.is_some() {}
        drop(rows);
        if free()? >= before {
            break;
        }
    }
    connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
}

impl Telemetry {
    fn clean(&self) -> Cleanup {
        let Some(inner) = self.inner() else {
            return Cleanup::Off;
        };
        // The writer creates the database, which may not be done yet.
        inner.link.ask(Message::Flush, BUSY);
        if inner.link.stats.state.load(Ordering::SeqCst) != AVAILABLE {
            return Cleanup::Unavailable;
        }
        let current = inner.link.stats.run.load(Ordering::SeqCst);
        let path = inner.directory.join(DATABASE);
        let stopping = || inner.stopping.load(Ordering::SeqCst);
        match purge(&path, current, Utc::now(), &stopping) {
            Ok(deleted) => Cleanup::Done(deleted),
            Err(_) => Cleanup::Failed,
        }
    }
}

impl Host {
    pub(crate) async fn clean_telemetry(&self) -> jobs::Report {
        let telemetry = self.telemetry().clone();
        let cleanup = tokio::task::spawn_blocking(move || telemetry.clean())
            .await
            .unwrap_or(Cleanup::Failed);
        match cleanup {
            Cleanup::Off => jobs::Report::skipped("Telemetry is off"),
            Cleanup::Unavailable => jobs::Report::failed("Telemetry is unavailable"),
            Cleanup::Failed => jobs::Report::failed("Telemetry could not be cleaned up"),
            Cleanup::Done(Deleted {
                logs: 0,
                spans: 0,
                points: 0,
            }) => jobs::Report::skipped("Nothing to delete"),
            Cleanup::Done(Deleted {
                logs,
                spans,
                points,
            }) => jobs::Report::succeeded(format!(
                "Deleted {logs} logs, {spans} spans, {points} metric points"
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use griddle_api::TelemetryLevel;

    use super::*;

    /// The cutoff dates of a run at noon Eastern on `date`.
    fn kept_from(date: &str) -> (String, String) {
        let now = New_York
            .from_local_datetime(
                &date
                    .parse::<NaiveDate>()
                    .unwrap()
                    .and_hms_opt(12, 0, 0)
                    .unwrap(),
            )
            .unwrap()
            .with_timezone(&Utc);
        let (records, points) = cutoffs(now);
        let shown = |nanos| {
            DateTime::from_timestamp_nanos(nanos)
                .with_timezone(&New_York)
                .format("%a %F %H:%M %Z")
                .to_string()
        };
        (shown(records), shown(points))
    }

    #[test]
    fn logs_and_spans_stay_for_four_working_days() {
        // The week of 2026-07-06, then the weekend and the Monday after it.
        for (date, cutoff) in [
            ("2026-07-06", "Tue 2026-06-30"),
            ("2026-07-07", "Wed 2026-07-01"),
            ("2026-07-08", "Thu 2026-07-02"),
            ("2026-07-09", "Fri 2026-07-03"),
            ("2026-07-10", "Mon 2026-07-06"),
            // Saturday: Monday the 6th is the first to have gone.
            ("2026-07-11", "Tue 2026-07-07"),
            ("2026-07-12", "Tue 2026-07-07"),
            ("2026-07-13", "Tue 2026-07-07"),
            ("2026-07-16", "Fri 2026-07-10"),
            // Friday's, Saturday's and Sunday's records go the next Friday.
            ("2026-07-17", "Mon 2026-07-13"),
        ] {
            assert_eq!(kept_from(date).0, format!("{cutoff} 00:00 EDT"), "{date}");
        }
    }

    #[test]
    fn a_cutoff_is_an_eastern_midnight_on_both_sides_of_a_clock_change() {
        for (date, records) in [
            ("2026-03-10", "Wed 2026-03-04 00:00 EST"),
            ("2026-03-16", "Tue 2026-03-10 00:00 EDT"),
            ("2026-11-04", "Thu 2026-10-29 00:00 EDT"),
            ("2026-11-09", "Tue 2026-11-03 00:00 EST"),
        ] {
            assert_eq!(kept_from(date).0, records, "{date}");
        }
        assert_eq!(kept_from("2026-04-08").1, "Sun 2026-03-08 00:00 EST");
    }

    #[test]
    fn a_host_that_has_been_told_to_stop_deletes_no_more() {
        let directory = tempfile::tempdir().unwrap();
        let telemetry = Telemetry::open(directory.path(), TelemetryLevel::Status, false);
        assert!(telemetry.flush(Duration::from_secs(20)));
        let db = Connection::open(directory.path().join(DATABASE)).unwrap();
        old_logs(&db, 1);
        telemetry.shutdown();
        telemetry.clean();
        assert_eq!(logs(&db), 1);
    }

    /// Adds `count` logs from long ago.
    fn old_logs(db: &Connection, count: usize) {
        db.execute(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
             INSERT INTO logs(run_id, time_unix_nano, severity_number, severity_text,
             event_name, target, body, attributes)
             SELECT 1, 0, 9, 'status', 'test.old', 'griddle_host', '', '{}' FROM n",
            [count as i64],
        )
        .unwrap();
    }

    fn logs(db: &Connection) -> i64 {
        db.query_row(
            "SELECT count(*) FROM logs WHERE event_name = 'test.old'",
            [],
            |row| row.get(0),
        )
        .unwrap()
    }

    #[test]
    fn a_cleanup_cut_off_between_batches_is_finished_by_the_next() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(DATABASE);
        let db = Connection::open(&path).unwrap();
        db.execute_batch(include_str!("schema.sql")).unwrap();
        old_logs(&db, 2 * BATCH + 1);
        // Told to stop once the first batch is gone.
        let asked = std::cell::Cell::new(0);
        let stopping = || asked.replace(asked.get() + 1) > 0;
        let deleted = purge(&path, 1, Utc::now(), &stopping).unwrap();
        assert_eq!(deleted.logs, BATCH);
        assert_eq!(logs(&db), BATCH as i64 + 1);
        let deleted = purge(&path, 1, Utc::now(), &|| false).unwrap();
        assert_eq!(deleted.logs, BATCH + 1);
        assert_eq!(logs(&db), 0);
    }

    #[test]
    fn metric_points_stay_for_a_calendar_month() {
        for (date, points) in [
            ("2026-07-15", "Mon 2026-06-15 00:00 EDT"),
            ("2027-03-31", "Sun 2027-02-28 00:00 EST"),
            // A leap year.
            ("2028-03-31", "Tue 2028-02-29 00:00 EST"),
            ("2027-01-31", "Thu 2026-12-31 00:00 EST"),
        ] {
            assert_eq!(kept_from(date).1, points, "{date}");
        }
    }
}
