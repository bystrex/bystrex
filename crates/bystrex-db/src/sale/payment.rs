//! Online payments of orders (`b_sale_order_payment` in Bitrix terms): one row
//! per attempt, with the provider's id and the last status it reported. An
//! order becomes paid only when the provider confirms the full amount.

use serde::Serialize;
use sqlx::FromRow;

use crate::error::DbError;
use crate::pool::Db;

pub(super) const SCHEMA: &str = r#"
CREATE TABLE sale_payments (
    id              INTEGER PRIMARY KEY,
    order_id        INTEGER NOT NULL REFERENCES sale_orders(id) ON DELETE CASCADE,
    provider        TEXT NOT NULL,
    idempotence_key TEXT NOT NULL UNIQUE,
    external_id     TEXT UNIQUE,
    status          TEXT NOT NULL DEFAULT 'new',
    amount          INTEGER NOT NULL,
    currency        TEXT NOT NULL,
    confirmation_url TEXT,
    created_at      TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at      TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX sale_payments_order ON sale_payments(order_id);
"#;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct PaymentRow {
    pub id: i64,
    pub order_id: i64,
    pub provider: String,
    pub idempotence_key: String,
    pub external_id: Option<String>,
    pub status: String,
    pub amount: i64,
    pub currency: String,
    pub confirmation_url: Option<String>,
}

macro_rules! columns {
    () => {
        "id, order_id, provider, idempotence_key, external_id, status, amount, currency, confirmation_url"
    };
}

/// A new attempt to pay the order for its full price; `None`: no such order,
/// or it is paid or canceled.
pub async fn start(
    db: &Db,
    order: i64,
    provider: &str,
    key: &str,
) -> Result<Option<PaymentRow>, DbError> {
    Ok(sqlx::query_as(concat!(
        "INSERT INTO sale_payments (order_id, provider, idempotence_key, amount, currency)
         SELECT id, ?2, ?3, price, currency FROM sale_orders
         WHERE id = ?1 AND paid = 0 AND canceled = 0
         RETURNING ",
        columns!()
    ))
    .bind(order)
    .bind(provider)
    .bind(key)
    .fetch_optional(db.write())
    .await?)
}

/// The last attempt that still waits for the buyer: its payment page can be reused.
pub async fn pending(db: &Db, order: i64) -> Result<Option<PaymentRow>, DbError> {
    Ok(sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        " FROM sale_payments WHERE order_id = ?1 AND status = 'pending'
          AND confirmation_url IS NOT NULL ORDER BY id DESC LIMIT 1"
    ))
    .bind(order)
    .fetch_optional(db.read())
    .await?)
}

pub async fn of_order(db: &Db, order: i64) -> Result<Vec<PaymentRow>, DbError> {
    Ok(sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        " FROM sale_payments WHERE order_id = ?1 ORDER BY id"
    ))
    .bind(order)
    .fetch_all(db.read())
    .await?)
}

/// The provider created the payment: its id, status and payment page.
pub async fn attach(
    db: &Db,
    id: i64,
    external_id: &str,
    status: &str,
    confirmation_url: Option<&str>,
) -> Result<(), DbError> {
    sqlx::query(
        "UPDATE sale_payments SET external_id = ?2, status = ?3, confirmation_url = ?4,
             updated_at = datetime('now') WHERE id = ?1",
    )
    .bind(id)
    .bind(external_id)
    .bind(status)
    .bind(confirmation_url)
    .execute(db.write())
    .await?;
    Ok(())
}

/// The provider could not create the payment.
pub async fn fail(db: &Db, id: i64) -> Result<(), DbError> {
    sqlx::query(
        "UPDATE sale_payments SET status = 'failed', updated_at = datetime('now') WHERE id = ?1",
    )
    .bind(id)
    .execute(db.write())
    .await?;
    Ok(())
}

/// What a confirmed status did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    /// No payment with this provider id.
    Unknown,
    /// The amount or currency differ from the attempt: nothing changed.
    Mismatch,
    /// The status was saved; `true` if the order became paid now.
    Saved(bool),
}

/// Saves the status the provider confirmed for its payment `external_id`, and
/// marks the order paid on `succeeded` with the full amount. A canceled order
/// stays unpaid: the payment shows in its card, and the money is returned by hand.
pub async fn settle(
    db: &Db,
    provider: &str,
    external_id: &str,
    status: &str,
    paid: bool,
    amount: i64,
    currency: &str,
) -> Result<Settled, DbError> {
    let mut tx = db.write().begin().await?;
    let row: Option<(i64, i64, i64, String)> = sqlx::query_as(
        "SELECT p.id, p.order_id, p.amount, p.currency FROM sale_payments p
         WHERE p.provider = ?1 AND p.external_id = ?2",
    )
    .bind(provider)
    .bind(external_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((id, order, want, want_currency)) = row else {
        return Ok(Settled::Unknown);
    };
    if want != amount || want_currency != currency {
        return Ok(Settled::Mismatch);
    }
    sqlx::query("UPDATE sale_payments SET status = ?2, updated_at = datetime('now') WHERE id = ?1")
        .bind(id)
        .bind(status)
        .execute(&mut *tx)
        .await?;
    let mut now_paid = false;
    if status == "succeeded" && paid {
        let done = sqlx::query(
            "UPDATE sale_orders SET paid = 1, updated_at = datetime('now')
             WHERE id = ?1 AND paid = 0 AND canceled = 0 AND price = ?2 AND currency = ?3",
        )
        .bind(order)
        .bind(amount)
        .bind(currency)
        .execute(&mut *tx)
        .await?;
        now_paid = done.rows_affected() == 1;
    }
    tx.commit().await?;
    if now_paid {
        crate::webhooks::delivery::order_event(db, "order.paid", order).await?;
    }
    Ok(Settled::Saved(now_paid))
}
