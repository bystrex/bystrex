//! Webhook deliveries: one row per event and subscription, sent at least once
//! and in event order for one object. A failed attempt is repeated with a
//! growing interval for a day; then the delivery fails and the subscription is
//! turned off with a note for the admin.

use serde::Serialize;
use serde_json::{json, Value};
use sqlx::FromRow;

use crate::error::DbError;
use crate::pool::Db;

/// Retries go on for this long after the event.
const GIVE_UP: &str = "-1 day";
/// The longest pause between attempts, seconds.
const MAX_PAUSE: i64 = 3600;
/// Response text kept per attempt, bytes.
pub const MAX_RESPONSE: usize = 1024;

/// A delivery to send now.
#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct Due {
    pub id: i64,
    pub webhook_id: i64,
    pub delivery: String,
    pub event: String,
    pub body: String,
    pub url: String,
    pub secret: String,
}

/// A delivery in the admin log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct Logged {
    pub id: i64,
    pub delivery: String,
    pub event: String,
    pub status: String,
    pub attempts: i64,
    pub created_at: String,
    pub code: Option<i64>,
    pub response: Option<String>,
}

fn new_id() -> Option<String> {
    let mut buf = [0u8; 16];
    getrandom::fill(&mut buf).ok()?;
    Some(buf.iter().map(|b| format!("{b:02x}")).collect())
}

/// Queues `event` about `object` (`order:7`) for every active subscription that
/// takes it: `data` for all, `full` for those that asked for full fields.
/// Returns how many deliveries were queued.
pub async fn enqueue(
    db: &Db,
    event: &str,
    object: &str,
    data: &Value,
    full: &Value,
) -> Result<usize, DbError> {
    let hooks = super::list(db).await?;
    let at: String = sqlx::query_scalar("SELECT strftime('%Y-%m-%dT%H:%M:%SZ', 'now')")
        .fetch_one(db.read())
        .await?;
    let mut queued = 0;
    for hook in hooks.iter().filter(|h| h.active && h.takes(event)) {
        let Some(delivery) = new_id() else {
            return Err(DbError::InvalidArgument("no random source".into()));
        };
        let body = json!({
            "id": delivery,
            "event": event,
            "at": at,
            "data": if hook.full_data { full } else { data },
        });
        sqlx::query(
            "INSERT INTO webhook_deliveries (webhook_id, delivery, event, object, body)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .bind(hook.id)
        .bind(&delivery)
        .bind(event)
        .bind(object)
        .bind(body.to_string())
        .execute(db.write())
        .await?;
        queued += 1;
    }
    Ok(queued)
}

/// Deliveries due now; one object's later events wait for its earlier ones.
pub async fn due(db: &Db, limit: u32) -> Result<Vec<Due>, DbError> {
    Ok(sqlx::query_as(
        "SELECT d.id, d.webhook_id, d.delivery, d.event, d.body, w.url, w.secret
         FROM webhook_deliveries d JOIN webhooks w ON w.id = d.webhook_id
         WHERE d.status = 'pending' AND d.next_at <= datetime('now') AND w.active = 1
           AND NOT EXISTS (SELECT 1 FROM webhook_deliveries e
                           WHERE e.webhook_id = d.webhook_id AND e.object = d.object
                             AND e.status = 'pending' AND e.id < d.id)
         ORDER BY d.id LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(db.read())
    .await?)
}

/// What an attempt led to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Delivered,
    /// Will be tried again in this many seconds.
    Retry(i64),
    /// A day of failures: the delivery failed and the subscription is off.
    GaveUp,
}

/// Records an attempt: the response code (none if there was no answer) and the
/// start of the response.
pub async fn record(
    db: &Db,
    id: i64,
    code: Option<u16>,
    response: &str,
    ok: bool,
) -> Result<Outcome, DbError> {
    let response: String = response.chars().take(MAX_RESPONSE).collect();
    let mut tx = db.write().begin().await?;
    sqlx::query("INSERT INTO webhook_attempts (delivery_id, code, response) VALUES (?1, ?2, ?3)")
        .bind(id)
        .bind(code.map(i64::from))
        .bind(&response)
        .execute(&mut *tx)
        .await?;
    let (attempts, expired, webhook): (i64, bool, i64) = sqlx::query_as(
        "UPDATE webhook_deliveries SET attempts = attempts + 1 WHERE id = ?1
         RETURNING attempts, created_at <= datetime('now', ?2), webhook_id",
    )
    .bind(id)
    .bind(GIVE_UP)
    .fetch_one(&mut *tx)
    .await?;
    let outcome = if ok {
        sqlx::query("UPDATE webhook_deliveries SET status = 'delivered' WHERE id = ?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        Outcome::Delivered
    } else if expired {
        sqlx::query("UPDATE webhook_deliveries SET status = 'failed' WHERE id = ?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE webhooks SET active = 0, disabled_reason = ?2 WHERE id = ?1")
            .bind(webhook)
            .bind("No successful delivery for a day.")
            .execute(&mut *tx)
            .await?;
        Outcome::GaveUp
    } else {
        let pause = (30_i64 << attempts.clamp(0, 20)).min(MAX_PAUSE);
        sqlx::query("UPDATE webhook_deliveries SET next_at = datetime('now', ?2) WHERE id = ?1")
            .bind(id)
            .bind(format!("+{pause} seconds"))
            .execute(&mut *tx)
            .await?;
        Outcome::Retry(pause)
    };
    tx.commit().await?;
    Ok(outcome)
}

/// "Retry" in the admin: the delivery is sent again now.
pub async fn retry(db: &Db, webhook: i64, id: i64) -> Result<bool, DbError> {
    let done = sqlx::query(
        "UPDATE webhook_deliveries SET status = 'pending', next_at = datetime('now'),
             created_at = datetime('now')
         WHERE id = ?1 AND webhook_id = ?2 AND status != 'pending'",
    )
    .bind(id)
    .bind(webhook)
    .execute(db.write())
    .await?;
    Ok(done.rows_affected() == 1)
}

/// The latest deliveries of a subscription with their last attempt.
pub async fn log(db: &Db, webhook: i64, limit: u32) -> Result<Vec<Logged>, DbError> {
    Ok(sqlx::query_as(
        "SELECT d.id, d.delivery, d.event, d.status, d.attempts, d.created_at, a.code, a.response
         FROM webhook_deliveries d
         LEFT JOIN webhook_attempts a ON a.id = (SELECT max(id) FROM webhook_attempts WHERE delivery_id = d.id)
         WHERE d.webhook_id = ?1 ORDER BY d.id DESC LIMIT ?2",
    )
    .bind(webhook)
    .bind(limit)
    .fetch_all(db.read())
    .await?)
}

/// Queues an order event. Without the opt-in the data has no buyer fields.
pub async fn order_event(db: &Db, event: &str, order: i64) -> Result<usize, DbError> {
    type Row = (
        i64,
        String,
        String,
        i64,
        bool,
        bool,
        String,
        String,
        String,
        String,
    );
    let row: Option<Row> = sqlx::query_as(
        "SELECT id, status, currency, price, paid, canceled, created_at, name, email, phone
         FROM sale_orders WHERE id = ?1",
    )
    .bind(order)
    .fetch_optional(db.read())
    .await?;
    let Some((id, status, currency, price, paid, canceled, created, name, email, phone)) = row
    else {
        return Ok(0);
    };
    let data = json!({
        "id": id, "status": status, "currency": currency, "price": price,
        "paid": paid, "canceled": canceled, "created_at": created,
    });
    let mut full = data.clone();
    full["buyer"] = json!({"name": name, "email": email, "phone": phone});
    enqueue(db, event, &format!("order:{id}"), &data, &full).await
}
