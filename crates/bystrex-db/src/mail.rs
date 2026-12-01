//! Mail and SMS events in the database: types, templates and the send queue.
//!
//! `send` puts an event with fields into the queue (possibly in the action's transaction);
//! the worker in `bystrex-web` takes `due`, sends emails by active
//! templates and records the outcome: `sent`, `partial`, `failed`, `no_template`.
//! A failed attempt is retried up to [`MAX_ATTEMPTS`] times with a growing delay.

use bystrex_core::mail::{Fields, Letter};
use serde::Serialize;
use sqlx::{FromRow, Sqlite, SqliteExecutor};

use crate::error::DbError;
use crate::pool::Db;

/// Send attempts before the `failed` status.
pub const MAX_ATTEMPTS: i64 = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct EventType {
    pub code: String,
    pub name: String,
    /// Field descriptions: lines `#FIELD# — what it is`.
    pub description: String,
    pub sort: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Email,
    Sms,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Email => "email",
            Kind::Sms => "sms",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct Template {
    pub id: i64,
    pub event_code: String,
    pub kind: String,
    pub active: bool,
    pub email_from: String,
    pub email_to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
    pub body_html: bool,
    pub updated_at: String,
}

impl Template {
    pub fn letter(&self) -> Letter {
        Letter {
            from: self.email_from.clone(),
            to: self.email_to.clone(),
            cc: self.cc.clone(),
            bcc: self.bcc.clone(),
            subject: self.subject.clone(),
            body: self.body.clone(),
            html: self.body_html,
        }
    }
}

/// Template fields for saving.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TemplateInput {
    pub event_code: String,
    pub active: bool,
    pub letter: Letter,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct MailEvent {
    pub id: i64,
    pub event_code: String,
    pub fields: String,
    pub status: String,
    pub attempts: i64,
    pub last_error: Option<String>,
    pub created_at: String,
    pub sent_at: Option<String>,
}

impl MailEvent {
    pub fn fields(&self) -> Fields {
        serde_json::from_str(&self.fields).unwrap_or_default()
    }
}

/// Event type code: uppercase ASCII letters, digits and `_`.
pub fn is_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= 100
        && code
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

pub async fn types(db: &Db) -> Result<Vec<EventType>, DbError> {
    Ok(sqlx::query_as::<Sqlite, EventType>(
        "SELECT code, name, description, sort FROM mail_event_types ORDER BY sort, code",
    )
    .fetch_all(db.read())
    .await?)
}

pub async fn event_type(db: &Db, code: &str) -> Result<Option<EventType>, DbError> {
    Ok(sqlx::query_as::<Sqlite, EventType>(
        "SELECT code, name, description, sort FROM mail_event_types WHERE code = ?1",
    )
    .bind(code)
    .fetch_optional(db.read())
    .await?)
}

/// Adds or changes an event type. `old` is the previous code when renaming:
/// templates move to the new code together with the type.
pub async fn save_type(db: &Db, old: Option<&str>, item: &EventType) -> Result<(), DbError> {
    if !is_code(&item.code) {
        return Err(DbError::InvalidArgument(format!(
            "event type code \"{}\": uppercase ASCII letters, digits and _",
            item.code
        )));
    }
    let taken = event_type(db, &item.code).await?.is_some();
    if taken && old != Some(item.code.as_str()) {
        return Err(DbError::InvalidArgument(format!(
            "event type {} already exists",
            item.code
        )));
    }
    let query = match old {
        Some(_) => {
            "UPDATE mail_event_types SET code = ?1, name = ?2, description = ?3, sort = ?4 \
             WHERE code = ?5"
        }
        None => {
            "INSERT INTO mail_event_types (code, name, description, sort) VALUES (?1, ?2, ?3, ?4)"
        }
    };
    sqlx::query(query)
        .bind(&item.code)
        .bind(&item.name)
        .bind(&item.description)
        .bind(item.sort)
        .bind(old)
        .execute(db.write())
        .await?;
    Ok(())
}

/// Deletes a type together with its templates.
pub async fn delete_type(db: &Db, code: &str) -> Result<bool, DbError> {
    let done = sqlx::query("DELETE FROM mail_event_types WHERE code = ?1")
        .bind(code)
        .execute(db.write())
        .await?;
    Ok(done.rows_affected() > 0)
}

const TEMPLATE_COLUMNS: &str = "id, event_code, kind, active, email_from, email_to, cc, bcc, \
     subject, body, body_html, updated_at";

/// Templates of one kind; `event` limits them to this type.
pub async fn templates(db: &Db, kind: Kind, event: Option<&str>) -> Result<Vec<Template>, DbError> {
    Ok(
        sqlx::query_as::<Sqlite, Template>(sqlx::AssertSqlSafe(format!(
            "SELECT {TEMPLATE_COLUMNS} FROM mail_templates \
         WHERE kind = ?1 AND (?2 IS NULL OR event_code = ?2) ORDER BY event_code, id"
        )))
        .bind(kind.as_str())
        .bind(event)
        .fetch_all(db.read())
        .await?,
    )
}

pub async fn template(db: &Db, id: i64) -> Result<Option<Template>, DbError> {
    Ok(
        sqlx::query_as::<Sqlite, Template>(sqlx::AssertSqlSafe(format!(
            "SELECT {TEMPLATE_COLUMNS} FROM mail_templates WHERE id = ?1"
        )))
        .bind(id)
        .fetch_optional(db.read())
        .await?,
    )
}

/// Adds (`id = None`) or changes a template; returns its ID.
pub async fn save_template(
    db: &Db,
    id: Option<i64>,
    kind: Kind,
    input: &TemplateInput,
) -> Result<i64, DbError> {
    if event_type(db, &input.event_code).await?.is_none() {
        return Err(DbError::InvalidArgument(format!(
            "event type {} not found",
            input.event_code
        )));
    }
    let l = &input.letter;
    let query = match id {
        Some(_) => {
            "UPDATE mail_templates SET event_code = ?1, kind = ?2, active = ?3, email_from = ?4, \
             email_to = ?5, cc = ?6, bcc = ?7, subject = ?8, body = ?9, body_html = ?10, \
             updated_at = datetime('now') WHERE id = ?11 RETURNING id"
        }
        None => {
            "INSERT INTO mail_templates (event_code, kind, active, email_from, email_to, cc, bcc, \
             subject, body, body_html) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) RETURNING id"
        }
    };
    let saved: Option<i64> = sqlx::query_scalar(query)
        .bind(&input.event_code)
        .bind(kind.as_str())
        .bind(input.active)
        .bind(&l.from)
        .bind(&l.to)
        .bind(&l.cc)
        .bind(&l.bcc)
        .bind(&l.subject)
        .bind(&l.body)
        .bind(l.html)
        .bind(id)
        .fetch_optional(db.write())
        .await?;
    saved.ok_or_else(|| DbError::InvalidArgument("template not found".into()))
}

pub async fn delete_template(db: &Db, id: i64) -> Result<bool, DbError> {
    let done = sqlx::query("DELETE FROM mail_templates WHERE id = ?1")
        .bind(id)
        .execute(db.write())
        .await?;
    Ok(done.rows_affected() > 0)
}

/// Queues an event. Accepts both the pool and the action's transaction.
pub async fn send<'e>(
    executor: impl SqliteExecutor<'e>,
    event: &str,
    fields: &Fields,
) -> Result<i64, DbError> {
    if !is_code(event) {
        return Err(DbError::InvalidArgument(format!(
            "mail event \"{event}\": expected a code like FEEDBACK_FORM"
        )));
    }
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO mail_events (event_code, fields) VALUES (?1, ?2) RETURNING id",
    )
    .bind(event)
    .bind(serde_json::to_string(fields)?)
    .fetch_one(executor)
    .await?;
    Ok(id)
}

const EVENT_COLUMNS: &str =
    "id, event_code, fields, status, attempts, last_error, created_at, sent_at";

/// Events due to be sent, in queue order.
pub async fn due(db: &Db, limit: u32) -> Result<Vec<MailEvent>, DbError> {
    Ok(
        sqlx::query_as::<Sqlite, MailEvent>(sqlx::AssertSqlSafe(format!(
            "SELECT {EVENT_COLUMNS} FROM mail_events \
         WHERE status = 'pending' AND run_at <= datetime('now') ORDER BY id LIMIT ?1"
        )))
        .bind(i64::from(limit))
        .fetch_all(db.read())
        .await?,
    )
}

/// The latest events, newest first; `status` limits them to this outcome.
pub async fn recent(db: &Db, status: Option<&str>, limit: u32) -> Result<Vec<MailEvent>, DbError> {
    Ok(
        sqlx::query_as::<Sqlite, MailEvent>(sqlx::AssertSqlSafe(format!(
            "SELECT {EVENT_COLUMNS} FROM mail_events WHERE (?1 IS NULL OR status = ?1) \
         ORDER BY id DESC LIMIT ?2"
        )))
        .bind(status)
        .bind(i64::from(limit))
        .fetch_all(db.read())
        .await?,
    )
}

/// Send outcome: `sent`, `partial` or `no_template`; `error` says what was not sent.
pub async fn finish(db: &Db, id: i64, status: &str, error: Option<&str>) -> Result<(), DbError> {
    sqlx::query(
        "UPDATE mail_events SET status = ?2, last_error = ?3, attempts = attempts + 1, \
         sent_at = datetime('now') WHERE id = ?1",
    )
    .bind(id)
    .bind(status)
    .bind(error)
    .execute(db.write())
    .await?;
    Ok(())
}

/// The attempt failed: retry after 1, 5, 25 minutes; after [`MAX_ATTEMPTS`], `failed`.
pub async fn retry(db: &Db, id: i64, error: &str) -> Result<(), DbError> {
    sqlx::query(
        "UPDATE mail_events SET attempts = attempts + 1, last_error = ?2, \
         status = CASE WHEN attempts + 1 >= ?3 THEN 'failed' ELSE 'pending' END, \
         run_at = datetime('now', '+' || (60 * (1 << (2 * MIN(attempts, 5)))) || ' seconds') \
         WHERE id = ?1",
    )
    .bind(id)
    .bind(error)
    .bind(MAX_ATTEMPTS)
    .execute(db.write())
    .await?;
    Ok(())
}

/// Deletes processed events older than `days` days; returns how many were deleted.
pub async fn purge(db: &Db, days: u32) -> Result<u64, DbError> {
    let done = sqlx::query(
        "DELETE FROM mail_events WHERE status != 'pending' \
         AND created_at < datetime('now', '-' || ?1 || ' days')",
    )
    .bind(i64::from(days))
    .execute(db.write())
    .await?;
    Ok(done.rows_affected())
}
