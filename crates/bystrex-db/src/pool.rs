//! SQLite pools: one for writing (exactly 1 connection) and one for reading (up to 16).

use std::path::Path;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteSynchronous,
};

use crate::changes::Changes;
use crate::error::DbError;
use crate::migrations;

pub const READ_CONNECTIONS: u32 = 16;

#[derive(Debug, Clone)]
pub struct Db {
    read: SqlitePool,
    write: SqlitePool,
    /// Site time zone offset in seconds: dates in the database are the site's local time.
    utc_offset: Arc<AtomicI32>,
    /// Data version for caches, raised by the write connection's hooks.
    changes: Arc<Changes>,
}

/// Pool options of a write connection that reports its changes to `changes`.
fn watched(options: SqlitePoolOptions, changes: &Arc<Changes>) -> SqlitePoolOptions {
    let changes = changes.clone();
    options.after_connect(move |conn, _| {
        let changes = changes.clone();
        Box::pin(async move { changes.watch(conn).await })
    })
}

/// Overall SQLite memory limit per process, in bytes (64 MB).
const SQLITE_HEAP_LIMIT: &str = "67108864";

/// Pool options shared by every pool. A local SQLite connection does not
/// drop, so the default check before each use (a round trip to the
/// connection thread, the cost of a whole query) is skipped.
fn pool_options() -> SqlitePoolOptions {
    SqlitePoolOptions::new().test_before_acquire(false)
}

fn base_options() -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .foreign_keys(true)
        .busy_timeout(Duration::from_millis(5000))
        .pragma("cache_size", "-64000")
        // `cache_size` is a per-connection limit, and there are up to 17 connections. The overall
        // SQLite memory limit per process: cache pages are reused rather than
        // allocated again, and a large import does not inflate memory.
        .pragma("soft_heap_limit", SQLITE_HEAP_LIMIT)
        .pragma("temp_store", "MEMORY")
}

impl Db {
    /// Sets the site time zone: activity dates are compared with it.
    pub fn set_utc_offset(&self, seconds: i32) {
        self.utc_offset.store(seconds, Ordering::Relaxed);
    }

    pub fn utc_offset(&self) -> i32 {
        self.utc_offset.load(Ordering::Relaxed)
    }

    /// SQLite modifier for `datetime('now', ?)`: the site's current time.
    pub(crate) fn now_modifier(&self) -> String {
        format!("{:+} seconds", self.utc_offset())
    }

    /// Opens (and creates if needed) the database file and applies core migrations.
    pub async fn open(path: &Path) -> Result<Self, DbError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|source| DbError::Io {
                path: dir.to_path_buf(),
                source,
            })?;
        }
        let options = base_options()
            .filename(path)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal);
        let changes = Arc::new(Changes::default());
        let write = watched(pool_options(), &changes)
            .max_connections(1)
            .connect_with(options.clone().create_if_missing(true))
            .await?;
        let read = pool_options()
            .max_connections(READ_CONNECTIONS)
            .connect_with(options.read_only(true))
            .await?;
        let db = Self {
            read,
            write,
            utc_offset: Arc::default(),
            changes,
        };
        migrations::apply(&db).await?;
        Ok(db)
    }

    /// Opens an existing database read-only, without migrations, for `bystrex check`.
    pub async fn open_read_only(path: &Path) -> Result<Self, DbError> {
        let pool = pool_options()
            .max_connections(2)
            .connect_with(base_options().filename(path).read_only(true))
            .await?;
        Ok(Self {
            read: pool.clone(),
            write: pool,
            utc_offset: Arc::default(),
            changes: Arc::default(),
        })
    }

    /// In-memory database (`sqlite::memory:`) for tests. Such a database has one connection,
    /// so reading and writing go through one pool.
    pub async fn memory() -> Result<Self, DbError> {
        let changes = Arc::new(Changes::default());
        let pool = watched(pool_options(), &changes)
            .max_connections(1)
            .min_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            // The name `:memory:` without the SQLITE_OPEN_MEMORY flag: with the flag SQLite also opens
            // the `VACUUM INTO` target in memory, and the backup never reaches the file.
            .connect_with(base_options().filename(":memory:"))
            .await?;
        let db = Self {
            read: pool.clone(),
            write: pool,
            utc_offset: Arc::default(),
            changes,
        };
        migrations::apply(&db).await?;
        Ok(db)
    }

    pub fn read(&self) -> &SqlitePool {
        &self.read
    }

    pub(crate) fn changes_arc(&self) -> Arc<Changes> {
        self.changes.clone()
    }

    /// Data version for caches: grows on every write that may change a page.
    pub fn changes(&self) -> &Changes {
        &self.changes
    }

    pub fn write(&self) -> &SqlitePool {
        &self.write
    }

    pub async fn close(&self) {
        self.read.close().await;
        self.write.close().await;
    }
}
