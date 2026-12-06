//! Orders for the admin section "Store → Orders": the list with a filter,
//! one order, and processing: payment and cancellation flags.

use serde::Serialize;
use sqlx::FromRow;

use super::order::{load, Order};
use crate::error::DbError;
use crate::pool::Db;

/// A row of the orders list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct Summary {
    pub id: i64,
    pub created_at: String,
    pub status: String,
    pub currency: String,
    pub price: i64,
    pub paid: bool,
    pub canceled: bool,
    pub name: String,
    pub email: String,
    pub delivery_service: Option<String>,
    pub delivery_uuid: Option<String>,
}

/// The list filter. Empty fields do not filter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    pub id: Option<i64>,
    pub paid: Option<bool>,
    pub canceled: Option<bool>,
    /// A substring of the buyer name or e-mail.
    pub buyer: String,
}

/// The filter condition, spliced into queries at compile time.
macro_rules! filter_where {
    () => {
        "WHERE (?1 IS NULL OR id = ?1)
   AND (?2 IS NULL OR paid = ?2)
   AND (?3 IS NULL OR canceled = ?3)
   AND (?4 = '' OR instr(lower(name), lower(?4)) > 0 OR instr(lower(email), lower(?4)) > 0)"
    };
}

/// One page of orders, newest first, and the number of matching orders.
pub async fn list(
    db: &Db,
    filter: &Filter,
    page: u64,
    size: u64,
) -> Result<(Vec<Summary>, u64), DbError> {
    let size = size.clamp(1, 500);
    let offset = page.saturating_sub(1).saturating_mul(size);
    let total: i64 = sqlx::query_scalar(concat!(
        "SELECT COUNT(*) FROM sale_orders ",
        filter_where!()
    ))
    .bind(filter.id)
    .bind(filter.paid)
    .bind(filter.canceled)
    .bind(&filter.buyer)
    .fetch_one(db.read())
    .await?;
    let rows = sqlx::query_as::<_, Summary>(concat!(
        "SELECT id, created_at, status, currency, price, paid, canceled, name, email, delivery_service, delivery_uuid FROM sale_orders ",
        filter_where!(),
        " ORDER BY id DESC LIMIT ?5 OFFSET ?6"
    ))
    .bind(filter.id)
    .bind(filter.paid)
    .bind(filter.canceled)
    .bind(&filter.buyer)
    .bind(i64::try_from(size).unwrap_or(500))
    .bind(i64::try_from(offset).unwrap_or(i64::MAX))
    .fetch_all(db.read())
    .await?;
    Ok((rows, u64::try_from(total).unwrap_or(0)))
}

/// An order by id.
pub async fn get(db: &Db, id: i64) -> Result<Option<Order>, DbError> {
    load(db, id, None).await
}

/// Marks an order paid or unpaid (`CSaleOrder::PayOrder`). A canceled order
/// cannot be paid. `false`: no such order or nothing changed.
pub async fn set_paid(db: &Db, id: i64, paid: bool) -> Result<bool, DbError> {
    let done = sqlx::query(
        "UPDATE sale_orders SET paid = ?2, updated_at = datetime('now')
         WHERE id = ?1 AND paid != ?2 AND (?2 = 0 OR canceled = 0)",
    )
    .bind(id)
    .bind(paid)
    .execute(db.write())
    .await?;
    if paid && done.rows_affected() == 1 {
        crate::webhooks::delivery::order_event(db, "order.paid", id).await?;
    }
    Ok(done.rows_affected() == 1)
}

/// Cancels an order or takes the cancellation back (`CSaleOrder::CancelOrder`).
/// A paid order cannot be canceled: the payment is returned first.
pub async fn set_canceled(db: &Db, id: i64, canceled: bool) -> Result<bool, DbError> {
    let done = sqlx::query(
        "UPDATE sale_orders SET canceled = ?2, updated_at = datetime('now')
         WHERE id = ?1 AND canceled != ?2 AND (?2 = 0 OR paid = 0)",
    )
    .bind(id)
    .bind(canceled)
    .execute(db.write())
    .await?;
    if canceled && done.rows_affected() == 1 {
        crate::webhooks::delivery::order_event(db, "order.canceled", id).await?;
    }
    Ok(done.rows_affected() == 1)
}
