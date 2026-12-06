//! Outgoing webhook subscriptions: an address, the events it takes, whether it
//! gets full order and user fields, and the signing secret. Deliveries and
//! their attempts are in [`delivery`].

use serde::Serialize;
use sqlx::FromRow;

use crate::error::DbError;
use crate::pool::Db;

pub mod delivery;

pub(crate) const SCHEMA: &str = r#"
CREATE TABLE webhooks (
    id         INTEGER PRIMARY KEY,
    url        TEXT NOT NULL,
    events     TEXT NOT NULL,
    full_data  INTEGER NOT NULL DEFAULT 0,
    secret     TEXT NOT NULL,
    active     INTEGER NOT NULL DEFAULT 1,
    disabled_reason TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE webhook_deliveries (
    id          INTEGER PRIMARY KEY,
    webhook_id  INTEGER NOT NULL REFERENCES webhooks(id) ON DELETE CASCADE,
    delivery    TEXT NOT NULL UNIQUE,
    event       TEXT NOT NULL,
    object      TEXT NOT NULL,
    body        TEXT NOT NULL,
    status      TEXT NOT NULL DEFAULT 'pending',
    attempts    INTEGER NOT NULL DEFAULT 0,
    next_at     TEXT NOT NULL DEFAULT (datetime('now')),
    created_at  TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX webhook_deliveries_due ON webhook_deliveries(status, next_at);
CREATE TABLE webhook_attempts (
    id          INTEGER PRIMARY KEY,
    delivery_id INTEGER NOT NULL REFERENCES webhook_deliveries(id) ON DELETE CASCADE,
    at          TEXT NOT NULL DEFAULT (datetime('now')),
    code        INTEGER,
    response    TEXT NOT NULL DEFAULT ''
);
"#;

/// Events a subscription can take.
pub const EVENTS: &[&str] = &["order.created", "order.paid", "order.canceled"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct Webhook {
    pub id: i64,
    pub url: String,
    /// Comma-separated event names.
    pub events: String,
    pub full_data: bool,
    #[serde(skip)]
    pub secret: String,
    pub active: bool,
    pub disabled_reason: Option<String>,
}

impl Webhook {
    pub fn takes(&self, event: &str) -> bool {
        self.events.split(',').any(|e| e.trim() == event)
    }
}

/// A new signing secret: 32 random bytes as hex.
pub fn new_secret() -> Option<String> {
    let mut buf = [0u8; 32];
    getrandom::fill(&mut buf).ok()?;
    Some(buf.iter().map(|b| format!("{b:02x}")).collect())
}

pub async fn list(db: &Db) -> Result<Vec<Webhook>, DbError> {
    Ok(sqlx::query_as(
        "SELECT id, url, events, full_data, secret, active, disabled_reason FROM webhooks ORDER BY id",
    )
    .fetch_all(db.read())
    .await?)
}

pub async fn get(db: &Db, id: i64) -> Result<Option<Webhook>, DbError> {
    Ok(sqlx::query_as(
        "SELECT id, url, events, full_data, secret, active, disabled_reason FROM webhooks WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(db.read())
    .await?)
}

/// Adds a subscription; the caller has checked the address. Returns its id.
pub async fn add(
    db: &Db,
    url: &str,
    events: &[&str],
    full_data: bool,
    secret: &str,
) -> Result<i64, DbError> {
    Ok(sqlx::query_scalar(
        "INSERT INTO webhooks (url, events, full_data, secret) VALUES (?1, ?2, ?3, ?4) RETURNING id",
    )
    .bind(url)
    .bind(events.join(","))
    .bind(full_data)
    .bind(secret)
    .fetch_one(db.write())
    .await?)
}

/// Changes a subscription; turning it on clears the reason it was turned off.
pub async fn update(
    db: &Db,
    id: i64,
    url: &str,
    events: &[&str],
    full_data: bool,
    active: bool,
) -> Result<bool, DbError> {
    let done = sqlx::query(
        "UPDATE webhooks SET url = ?2, events = ?3, full_data = ?4, active = ?5,
             disabled_reason = CASE WHEN ?5 THEN NULL ELSE disabled_reason END
         WHERE id = ?1",
    )
    .bind(id)
    .bind(url)
    .bind(events.join(","))
    .bind(full_data)
    .bind(active)
    .execute(db.write())
    .await?;
    Ok(done.rows_affected() == 1)
}

pub async fn delete(db: &Db, id: i64) -> Result<bool, DbError> {
    let done = sqlx::query("DELETE FROM webhooks WHERE id = ?1")
        .bind(id)
        .execute(db.write())
        .await?;
    Ok(done.rows_affected() == 1)
}

/// Turns a subscription off with the reason shown in the admin.
pub async fn disable(db: &Db, id: i64, reason: &str) -> Result<(), DbError> {
    sqlx::query("UPDATE webhooks SET active = 0, disabled_reason = ?2 WHERE id = ?1")
        .bind(id)
        .bind(reason)
        .execute(db.write())
        .await?;
    Ok(())
}
