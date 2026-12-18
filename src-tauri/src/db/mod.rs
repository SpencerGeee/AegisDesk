pub mod hybrid_rag;
pub mod project_repo;

use rusqlite::{ffi::sqlite3_auto_extension, Connection, Result};
use sqlite_vec::sqlite3_vec_init;
use std::sync::{Arc, Mutex, Once};

static REGISTER_VEC: Once = Once::new();
const MIGRATION_001: &str = include_str!("../../migrations/001_init.sql");
const MIGRATION_002: &str = include_str!("../../migrations/002_dom_context.sql");

pub fn open_database(path: &std::path::Path) -> Result<Connection> {
    REGISTER_VEC.call_once(|| unsafe {
        #[allow(clippy::missing_transmute_annotations)]
        sqlite3_auto_extension(Some(std::mem::transmute(sqlite3_vec_init as *const ())));
    });
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;",
    )?;
    conn.execute_batch(MIGRATION_001)?;
    // 002 rebuilds screen_snapshots to admit 'dom_context' rows; run it only
    // when the live CHECK still lacks the value (idempotent across restarts).
    let has_dom: bool = conn
        .query_row("SELECT COALESCE(sql, '') LIKE '%dom_context%' FROM sqlite_master WHERE type = 'table' AND name = 'screen_snapshots'", [], |r| r.get(0))
        .unwrap_or(false);
    if !has_dom {
        conn.execute_batch(MIGRATION_002)?;
    }
    Ok(conn)
}

/// Single-writer connection. ponytail: one mutexed connection; add an r2d2 read pool if UI reads contend with indexing.
#[derive(Clone)]
pub struct Db(Arc<Mutex<Connection>>);

impl Db {
    pub fn open(path: &std::path::Path) -> anyhow::Result<Self> {
        Ok(Self(Arc::new(Mutex::new(open_database(path)?))))
    }

    #[cfg(test)]
    pub fn memory() -> Self {
        Self::open(std::path::Path::new(":memory:")).expect("in-memory db")
    }

    /// Run blocking SQLite work off the async runtime. The lock never crosses an `.await`.
    pub async fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> anyhow::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        let inner = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let mut conn = inner.lock().map_err(|_| anyhow::anyhow!("db mutex poisoned"))?;
            f(&mut conn)
        })
        .await?
    }

    pub fn blocking<T>(&self, f: impl FnOnce(&mut Connection) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let mut conn = self.0.lock().map_err(|_| anyhow::anyhow!("db mutex poisoned"))?;
        f(&mut conn)
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn new_id() -> String {
    uuid::Uuid::now_v7().to_string()
}

pub fn embedding_bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_vec_cosine_search_in_memory() {
        let db = Db::memory();
        db.blocking(|c| {
            c.execute(
                "INSERT INTO projects(id,name,created_at,updated_at) VALUES ('p','p',0,0)",
                [],
            )?;
            for (i, v) in [[1.0f32, 0.0], [0.0, 1.0], [0.7, 0.7]].iter().enumerate() {
                let mut e = vec![0f32; 384];
                e[0] = v[0];
                e[1] = v[1];
                c.execute(
                    "INSERT INTO chunks_vec(chunk_rowid, project_id, embedding) VALUES (?1,'p',?2)",
                    rusqlite::params![i as i64 + 1, embedding_bytes(&e)],
                )?;
            }
            let mut q = vec![0f32; 384];
            q[0] = 1.0;
            let top: i64 = c.query_row(
                "SELECT chunk_rowid FROM chunks_vec WHERE project_id='p' AND embedding MATCH ?1 AND k = 1",
                [embedding_bytes(&q)],
                |r| r.get(0),
            )?;
            assert_eq!(top, 1);
            Ok(())
        })
        .unwrap();
    }
}
