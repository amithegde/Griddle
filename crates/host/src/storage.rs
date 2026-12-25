use std::{
    fs::{self, File, OpenOptions},
    path::Path,
    sync::Mutex,
};

use rusqlite::{Connection, Transaction, TransactionBehavior};
use serde::{Serialize, de::DeserializeOwned};

use crate::{Failure, Result};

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
        conn.busy_timeout(std::time::Duration::from_secs(2))?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        match tx.pragma_query_value::<i64, _>(None, "user_version", |row| row.get(0))? {
            0 => tx.execute_batch(include_str!("schema.sql"))?,
            1 => {}
            _ => return Err("Unsupported Griddle database version".into()),
        }
        tx.commit()?;
        Ok(Self {
            conn: Mutex::new(conn),
            _instance_lock: lock,
        })
    }

    pub fn read<T>(&self, action: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let conn = self.conn.lock().map_err(|_| Failure::internal())?;
        action(&conn)
    }

    pub fn write<T>(&self, action: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        let mut conn = self.conn.lock().map_err(|_| Failure::internal())?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = action(&tx)?;
        tx.commit()?;
        Ok(result)
    }
}

pub(crate) fn json(value: &impl Serialize) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}

pub(crate) fn decode<T: DeserializeOwned>(value: &str) -> Result<T> {
    Ok(serde_json::from_str(value)?)
}
