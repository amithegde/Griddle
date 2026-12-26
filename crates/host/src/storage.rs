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
        if !(0..=3).contains(&version) {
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
