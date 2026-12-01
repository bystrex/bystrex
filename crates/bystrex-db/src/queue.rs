//! Queue of asynchronous events (`after:*`).
//!
//! An event is written in the same transaction as the action and runs
//! after the response, with retries. The guarantee is "at least once": the record stays
//! in the database until the handlers finish, and survives a process restart.
//! Queue time is UTC.

use serde_json::Value;
use sqlx::{Sqlite, SqliteExecutor};

use crate::error::DbError;
use crate::pool::Db;

/// How many attempts before an event is marked as failed for good.
pub const MAX_ATTEMPTS: i64 = 8;

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct QueuedEvent {
    pub id: i64,
    pub name: String,
    pub payload: String,
    pub attempts: i64,
    pub last_error: Option<String>,
    pub failed: bool,
}

impl QueuedEvent {
    pub fn data(&self) -> Value {
        serde_json::from_str(&self.payload).unwrap_or(Value::Null)
    }
}

/// Queues an event. Accepts both the pool and the action's transaction.
pub async fn push<'e>(
    executor: impl SqliteExecutor<'e>,
    name: &str,
    data: &Value,
) -> Result<i64, DbError> {
    let id: i64 =
        sqlx::query_scalar("INSERT INTO event_queue (name, payload) VALUES (?1, ?2) RETURNING id")
            .bind(name)
            .bind(data.to_string())
            .fetch_one(executor)
            .await?;
    Ok(id)
}

/// Events due to run, in queue order.
pub async fn due(db: &Db, limit: u32) -> Result<Vec<QueuedEvent>, DbError> {
    Ok(sqlx::query_as::<Sqlite, QueuedEvent>(
        "SELECT id, name, payload, attempts, last_error, failed FROM event_queue \
         WHERE failed = 0 AND run_at <= datetime('now') ORDER BY id LIMIT ?1",
    )
    .bind(i64::from(limit))
    .fetch_all(db.read())
    .await?)
}

/// All queue events, including failed ones, in queue order.
pub async fn all(db: &Db, limit: u32) -> Result<Vec<QueuedEvent>, DbError> {
    Ok(sqlx::query_as::<Sqlite, QueuedEvent>(
        "SELECT id, name, payload, attempts, last_error, failed FROM event_queue \
         ORDER BY id LIMIT ?1",
    )
    .bind(i64::from(limit))
    .fetch_all(db.read())
    .await?)
}

/// The event has run and is removed from the queue.
pub async fn done(db: &Db, id: i64) -> Result<(), DbError> {
    sqlx::query("DELETE FROM event_queue WHERE id = ?1")
        .bind(id)
        .execute(db.write())
        .await?;
    Ok(())
}

/// The attempt failed: retry with a growing delay; after `MAX_ATTEMPTS`, give up.
pub async fn retry(db: &Db, id: i64, error: &str) -> Result<(), DbError> {
    sqlx::query(
        "UPDATE event_queue SET attempts = attempts + 1, last_error = ?2, \
         failed = (attempts + 1 >= ?3), \
         run_at = datetime('now', '+' || (5 * (1 << MIN(attempts, 10))) || ' seconds') \
         WHERE id = ?1",
    )
    .bind(id)
    .bind(error)
    .bind(MAX_ATTEMPTS)
    .execute(db.write())
    .await?;
    Ok(())
}

/// Queue size: waiting to run and given up.
pub async fn stats(db: &Db) -> Result<(i64, i64), DbError> {
    let row: (i64, i64) = sqlx::query_as(
        "SELECT COALESCE(SUM(failed = 0), 0), COALESCE(SUM(failed = 1), 0) FROM event_queue",
    )
    .fetch_one(db.read())
    .await?;
    Ok(row)
}
