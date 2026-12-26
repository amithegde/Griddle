use std::{
    fs::{self, File, OpenOptions},
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Serialize, de::DeserializeOwned};

use crate::{Failure, Result};

/// A read or write slower than this is recorded.
const SLOW: Duration = Duration::from_millis(500);

/// Version 4 added named strategies and positions backed by orders.
const VERSION_4: &str = "
    CREATE TABLE strategies (
        id TEXT PRIMARY KEY NOT NULL,
        name TEXT NOT NULL COLLATE NOCASE UNIQUE
    );
    CREATE TABLE tracked_positions (
        id TEXT PRIMARY KEY NOT NULL,
        strategy_id TEXT REFERENCES strategies(id),
        name TEXT NOT NULL,
        symbol TEXT NOT NULL,
        mode TEXT NOT NULL CHECK(mode IN ('paper', 'live')),
        account TEXT CHECK((mode='paper') = (account IS NULL)),
        created_at INTEGER NOT NULL
    );
    CREATE TABLE position_orders (
        order_id TEXT PRIMARY KEY NOT NULL REFERENCES order_history(id),
        position_id TEXT NOT NULL REFERENCES tracked_positions(id),
        role TEXT NOT NULL CHECK(role IN ('opening', 'adjustment', 'closing'))
    );
    CREATE INDEX position_orders_position ON position_orders(position_id);
    PRAGMA user_version = 4;
";

/// Version 3 added what each job's runs did.
const VERSION_3: &str = "
    CREATE TABLE job_runs (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        job TEXT NOT NULL,
        body TEXT NOT NULL
    );
    CREATE INDEX job_runs_job ON job_runs(job, id);
    PRAGMA user_version = 3;
";

/// Version 2 added the settings the user chose. They are not secrets.
const VERSION_2: &str = "
    CREATE TABLE settings (name TEXT PRIMARY KEY NOT NULL, value INTEGER NOT NULL);
    PRAGMA user_version = 2;
";

pub(crate) struct Store {
    conn: Mutex<Connection>,
    _instance_lock: File,
}

impl Store {
    pub fn open(directory: &Path) -> std::result::Result<Self, Box<dyn std::error::Error>> {
        fs::create_dir_all(directory)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(directory.join("host.lock"))?;
        lock.try_lock()?;
        let mut conn = Connection::open(directory.join("griddle.sqlite3"))?;
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.busy_timeout(Duration::from_secs(2))?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version = tx.pragma_query_value::<i64, _>(None, "user_version", |row| row.get(0))?;
        if !(0..=10).contains(&version) {
            return Err("Unsupported Griddle database version".into());
        }
        if version == 0 {
            tx.execute_batch(include_str!("schema.sql"))?;
        }
        if version < 2 {
            tx.execute_batch(VERSION_2)?;
        }
        if version < 3 {
            tx.execute_batch(VERSION_3)?;
        }
        if version < 4 {
            tx.execute_batch(VERSION_4)?;
        }
        if version < 5 {
            tx.execute_batch(
                "CREATE TABLE job_identities (kind TEXT PRIMARY KEY NOT NULL, id TEXT NOT NULL UNIQUE, name TEXT NOT NULL);
                 CREATE TABLE job_run_identities (sequence INTEGER PRIMARY KEY AUTOINCREMENT, entry INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE, id TEXT NOT NULL UNIQUE);
                 CREATE INDEX job_run_identities_entry ON job_run_identities(entry, sequence);
                 PRAGMA user_version = 5;"
            )?;
            for (kind, name) in crate::job_control::job_names() {
                tx.execute(
                    "INSERT INTO job_identities(kind,id,name) VALUES(?1,?2,?3)",
                    params![kind, crate::trades::id("job"), name],
                )?;
            }
            let mut statement = tx.prepare("SELECT id FROM job_runs")?;
            for entry in statement.query_map([], |row| row.get::<_, i64>(0))? {
                tx.execute(
                    "INSERT INTO job_run_identities(entry,id) VALUES(?1,?2)",
                    params![entry?, crate::trades::id("run")],
                )?;
            }
        }
        if version < 6 {
            tx.execute_batch(
                "ALTER TABLE order_history ADD COLUMN retry_fills_until INTEGER;
                 PRAGMA user_version = 6;",
            )?;
        }
        if version < 7 {
            tx.execute_batch(
                "CREATE TABLE position_capture_queue (
                     id INTEGER PRIMARY KEY CHECK(id = 1),
                     scheduled_at INTEGER,
                     run_id TEXT,
                     started_at INTEGER,
                     trigger TEXT
                 );
                 INSERT INTO position_capture_queue(id) VALUES(1);
                 CREATE TABLE position_price_samples (
                     position_id TEXT NOT NULL REFERENCES tracked_positions(id),
                     captured_at INTEGER NOT NULL,
                     run_id TEXT NOT NULL,
                     legs TEXT NOT NULL,
                     PRIMARY KEY(position_id, captured_at)
                 ) WITHOUT ROWID;
                 PRAGMA user_version = 7;",
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO job_identities(kind,id,name) VALUES(?1,?2,?3)",
                params![
                    crate::capture::KIND,
                    crate::trades::id("job"),
                    crate::capture::NAME
                ],
            )?;
        }
        if version < 8 {
            tx.execute_batch(
                "CREATE TABLE schwab_default (
                     id INTEGER PRIMARY KEY CHECK(id = 1),
                     account TEXT NOT NULL,
                     revision INTEGER NOT NULL
                 );
                 PRAGMA user_version = 8;",
            )?;
        }
        if version < 9 {
            tx.execute_batch(
                "CREATE TABLE strategy_accounts (
                     strategy_id TEXT PRIMARY KEY NOT NULL REFERENCES strategies(id),
                     account TEXT NOT NULL
                 );
                 PRAGMA user_version = 9;",
            )?;
        }
        if version < 10 {
            tx.execute_batch(
                "CREATE TABLE order_batches (
                     id TEXT PRIMARY KEY NOT NULL,
                     body TEXT NOT NULL,
                     idempotency_key TEXT UNIQUE,
                     position_id TEXT REFERENCES tracked_positions(id),
                     stopped TEXT
                 );
                 PRAGMA user_version = 10;",
            )?;
        }
        tx.commit()?;
        Ok(Self {
            conn: Mutex::new(conn),
            _instance_lock: lock,
        })
    }

    /// A setting the user chose, if any.
    pub fn setting(&self, name: &str) -> Result<Option<i64>> {
        self.read(|db| {
            Ok(db
                .query_row("SELECT value FROM settings WHERE name=?1", [name], |row| {
                    row.get(0)
                })
                .optional()?)
        })
    }

    /// A setting that is off until the user turns it on.
    pub fn flag(&self, name: &str) -> Result<bool> {
        Ok(self.setting(name)?.is_some_and(|value| value != 0))
    }

    /// Saves all of `settings`, or none of them.
    pub fn save_settings(&self, settings: &[(&str, i64)]) -> Result<()> {
        self.write(|tx| {
            for (name, value) in settings {
                tx.execute(
                    "INSERT INTO settings (name, value) VALUES (?1, ?2)
                     ON CONFLICT(name) DO UPDATE SET value=excluded.value",
                    params![name, value],
                )?;
            }
            Ok(())
        })
    }

    pub fn read<T>(&self, action: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        timed(|| {
            let conn = self.conn.lock().map_err(|_| Failure::internal())?;
            action(&conn)
        })
    }

    pub fn write<T>(&self, action: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        timed(|| {
            let mut conn = self.conn.lock().map_err(|_| Failure::internal())?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let result = action(&tx)?;
            tx.commit()?;
            Ok(result)
        })
    }
}

fn timed<T>(action: impl FnOnce() -> T) -> T {
    let began = Instant::now();
    let result = action();
    if began.elapsed() > SLOW {
        tracing::warn!(name: "storage.slow", "Host storage was slow");
    }
    result
}

pub(crate) fn json(value: &impl Serialize) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}

pub(crate) fn decode<T: DeserializeOwned>(value: &str) -> Result<T> {
    Ok(serde_json::from_str(value)?)
}
