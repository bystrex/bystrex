//! Event log: every change from the admin, with its author.

use serde::Serialize;
use sqlx::FromRow;

use crate::error::DbError;
use crate::pool::Db;

/// A log entry.
#[derive(Debug, Clone, Default)]
pub struct Entry<'a> {
    pub user_id: Option<i64>,
    /// Module: `main`, `iblock`, ...
    pub module: &'a str,
    /// Action: `element.add`, `user.update`, `login`, ...
    pub action: &'a str,
    pub object_kind: &'a str,
    pub object_id: String,
    pub description: String,
}

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct LogRow {
    pub id: i64,
    pub at: String,
    pub user_id: Option<i64>,
    /// Author login, if the user exists.
    pub login: Option<String>,
    pub module: String,
    pub action: String,
    pub object_kind: String,
    pub object_id: String,
    pub description: String,
}

pub async fn push(db: &Db, entry: &Entry<'_>) -> Result<(), DbError> {
    sqlx::query(
        "INSERT INTO event_log (at, user_id, module, action, object_kind, object_id, description)
         VALUES (datetime('now', ?1), ?2, ?3, ?4, ?5, ?6, ?7)",
    )
    .bind(db.now_modifier())
    .bind(entry.user_id)
    .bind(entry.module)
    .bind(entry.action)
    .bind(entry.object_kind)
    .bind(&entry.object_id)
    .bind(&entry.description)
    .execute(db.write())
    .await?;
    Ok(())
}

/// The latest entries, newest first.
pub async fn recent(db: &Db, limit: u32) -> Result<Vec<LogRow>, DbError> {
    recent_in(db, None, limit).await
}

/// The latest entries of a module (`None` means all), newest first.
pub async fn recent_in(db: &Db, module: Option<&str>, limit: u32) -> Result<Vec<LogRow>, DbError> {
    Ok(sqlx::query_as::<_, LogRow>(
        "SELECT l.id, l.at, l.user_id, u.login, l.module, l.action, l.object_kind,
                l.object_id, l.description
           FROM event_log l LEFT JOIN users u ON u.id = l.user_id
          WHERE ?2 IS NULL OR l.module = ?2
          ORDER BY l.id DESC LIMIT ?1",
    )
    .bind(i64::from(limit))
    .bind(module)
    .fetch_all(db.read())
    .await?)
}

/// How many times an action on an object was logged in the last `minutes` minutes.
pub async fn count_recent(
    db: &Db,
    action: &str,
    object_id: &str,
    minutes: u32,
) -> Result<i64, DbError> {
    Ok(sqlx::query_scalar(
        "SELECT COUNT(*) FROM event_log
          WHERE action = ?1 AND object_id = ?2 AND at >= datetime('now', ?3, ?4)",
    )
    .bind(action)
    .bind(object_id)
    .bind(db.now_modifier())
    .bind(format!("-{minutes} minutes"))
    .fetch_one(db.read())
    .await?)
}
