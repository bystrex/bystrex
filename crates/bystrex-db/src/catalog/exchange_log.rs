//! 1C exchange session log: every 1C request is a row with the mode,
//! file and the site's response. Repeated `progress` for one file merge into one
//! row with a counter. The last [`KEEP_ROWS`] rows are kept for no longer than
//! [`KEEP_DAYS`] days: the log is written even before login, so it cannot be inflated by brute force.

use serde::Serialize;
use sqlx::FromRow;

use crate::error::DbError;
use crate::pool::Db;

pub const KEEP_DAYS: u32 = 90;
pub const KEEP_ROWS: i64 = 20_000;

pub(super) const SCHEMA: &str = r#"
CREATE TABLE exchange_1c_log (
    id       INTEGER PRIMARY KEY,
    session  TEXT,
    user_id  INTEGER REFERENCES users(id) ON DELETE SET NULL,
    at       TEXT NOT NULL,
    mode     TEXT NOT NULL,
    filename TEXT NOT NULL DEFAULT '',
    status   TEXT NOT NULL,
    message  TEXT NOT NULL DEFAULT '',
    repeats  INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX exchange_1c_log_session ON exchange_1c_log(session, id);
"#;

/// A session step.
#[derive(Debug, Clone, Default)]
pub struct Step<'a> {
    /// Session; `None` means a request without a valid session (a failed login).
    pub session: Option<&'a str>,
    pub user_id: Option<i64>,
    pub mode: &'a str,
    pub filename: &'a str,
    /// `success`, `progress`, `failure` or empty for a response without a status.
    pub status: &'a str,
    pub message: &'a str,
}

/// A log row. Fields are as 1C sent them and the site answered: they must be
/// escaped on output.
#[derive(Debug, Clone, FromRow, Serialize)]
pub struct StepRow {
    pub at: String,
    pub mode: String,
    pub filename: String,
    pub status: String,
    pub message: String,
    pub repeats: i64,
}

/// A whole session: start, end, who, how many steps and errors.
#[derive(Debug, Clone, FromRow, Serialize)]
pub struct SessionRow {
    pub session: String,
    pub started: String,
    pub finished: String,
    pub login: Option<String>,
    pub steps: i64,
    pub failures: i64,
    pub last_mode: String,
    pub last_message: String,
}

/// Mode, file name and response text are truncated: they come from 1C or a foreign client.
fn clip(text: &str, max: usize) -> &str {
    match text.char_indices().nth(max) {
        Some((i, _)) => &text[..i],
        None => text,
    }
}

pub async fn push(db: &Db, step: &Step<'_>) -> Result<(), DbError> {
    let (mode, filename, message) = (
        clip(step.mode, 32),
        clip(step.filename, 255),
        clip(step.message, 2000),
    );
    let mut tx = db.write().begin().await?;
    if step.status == "progress" {
        let merged = sqlx::query(
            "UPDATE exchange_1c_log SET at = datetime('now', ?1), message = ?5, repeats = repeats + 1
             WHERE id = (SELECT MAX(id) FROM exchange_1c_log WHERE session IS ?2)
               AND mode = ?3 AND filename = ?4 AND status = 'progress'",
        )
        .bind(db.now_modifier())
        .bind(step.session)
        .bind(mode)
        .bind(filename)
        .bind(message)
        .execute(&mut *tx)
        .await?;
        if merged.rows_affected() > 0 {
            tx.commit().await?;
            return Ok(());
        }
    }
    sqlx::query(
        "INSERT INTO exchange_1c_log (session, user_id, at, mode, filename, status, message)
         VALUES (?1, ?2, datetime('now', ?3), ?4, ?5, ?6, ?7)",
    )
    .bind(step.session)
    .bind(step.user_id)
    .bind(db.now_modifier())
    .bind(mode)
    .bind(filename)
    .bind(step.status)
    .bind(message)
    .execute(&mut *tx)
    .await?;
    if step.mode == "checkauth" {
        sqlx::query(
            "DELETE FROM exchange_1c_log WHERE at < datetime('now', ?1)
               OR id <= (SELECT MAX(id) FROM exchange_1c_log) - ?2",
        )
        .bind(format!("-{KEEP_DAYS} days"))
        .bind(KEEP_ROWS)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// The latest sessions, newest first. Requests without a session form a separate row
/// with an empty `session`.
pub async fn sessions(db: &Db, limit: u32) -> Result<Vec<SessionRow>, DbError> {
    Ok(sqlx::query_as::<_, SessionRow>(
        "WITH s AS (
           SELECT session, MIN(at) AS started, MAX(at) AS finished, MAX(user_id) AS uid,
                  COUNT(*) AS steps, SUM(status = 'failure') AS failures, MAX(id) AS last
           FROM exchange_1c_log GROUP BY session ORDER BY last DESC LIMIT ?1
         )
         SELECT COALESCE(s.session, '') AS session, s.started, s.finished, u.login,
                s.steps, s.failures, x.mode AS last_mode, x.message AS last_message
         FROM s JOIN exchange_1c_log x ON x.id = s.last
         LEFT JOIN users u ON u.id = s.uid
         ORDER BY s.last DESC",
    )
    .bind(limit)
    .fetch_all(db.read())
    .await?)
}

/// Session steps in order; an empty `session` means requests without a session.
pub async fn steps(db: &Db, session: &str, limit: u32) -> Result<Vec<StepRow>, DbError> {
    let session = (!session.is_empty()).then_some(session);
    Ok(sqlx::query_as::<_, StepRow>(
        "SELECT at, mode, filename, status, message, repeats FROM (
           SELECT * FROM exchange_1c_log WHERE session IS ?1 ORDER BY id DESC LIMIT ?2
         ) ORDER BY id",
    )
    .bind(session)
    .bind(limit)
    .fetch_all(db.read())
    .await?)
}
