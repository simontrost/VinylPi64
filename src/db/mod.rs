mod history;
mod runtime;
mod schema;
mod statistics;
#[cfg(test)]
mod tests;

use anyhow::{Result, ensure};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params, types::ValueRef};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Clone)]
pub struct Db(Arc<Mutex<Connection>>);
pub fn rows(c: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<Vec<Value>> {
    let mut stmt = c.prepare(sql)?;
    let names = stmt.column_names().map(str::to_owned).collect::<Vec<_>>();
    let result = stmt
        .query_map(args, |r| {
            let mut obj = serde_json::Map::new();
            for (i, n) in names.iter().enumerate() {
                let v = match r.get_ref(i)? {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(v) => json!(v),
                    ValueRef::Real(v) => json!(v),
                    ValueRef::Text(v) => json!(String::from_utf8_lossy(v)),
                    ValueRef::Blob(_) => Value::Null,
                };
                obj.insert(n.clone(), v);
            }
            Ok(Value::Object(obj))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(result)
}
/// Create an explicit, consistent SQLite snapshot, including committed WAL data.
pub fn snapshot(source: &Path, dest: &Path) -> Result<()> {
    let c = Connection::open_with_flags(source, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut to = Connection::open(dest)?;
    rusqlite::backup::Backup::new(&c, &mut to)?.run_to_completion(
        128,
        Duration::from_millis(10),
        None,
    )?;
    let check: String = to.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    ensure!(check == "ok", "Database integrity check failed");
    Ok(())
}
impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL;")?;

        let db = Self(Arc::new(Mutex::new(connection)));
        db.with(schema::initialize_schema)?;
        Ok(db)
    }
    pub fn with<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut c = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("Database mutex poisoned"))?;
        f(&mut c)
    }
    pub async fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let d = self.clone();
        tokio::task::spawn_blocking(move || d.with(f)).await?
    }
    pub fn query(&self, sql: &str, args: impl rusqlite::Params) -> Result<Vec<Value>> {
        self.with(|c| rows(c, sql, args))
    }
    pub fn cache(&self, key: &str) -> Result<Option<Value>> {
        self.with(|c| {
            let s: Option<String> = c
                .query_row(
                    "SELECT payload FROM rust_cache WHERE key=? AND expires>?",
                    params![key, Utc::now().timestamp()],
                    |r| r.get(0),
                )
                .optional()?;
            s.map(|s| Ok(serde_json::from_str(&s)?)).transpose()
        })
    }
    pub fn put_cache(&self, key: &str, v: &Value, ttl: i64) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT OR REPLACE INTO rust_cache VALUES(?,?,?)",
                params![key, v.to_string(), Utc::now().timestamp() + ttl],
            )?;
            Ok(())
        })
    }
}
