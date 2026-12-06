//! The basket: rows of a basket owner (`FUSER`), adding, quantity, "Delay",
//! removal, merging a guest basket into the user's on login.
//!
//! Every change takes the owner: a row of another owner is not found, so a
//! row id sent from a form cannot touch a foreign basket.

use bystrex_core::money::Fixed;
use serde::Serialize;

use super::basket_price::{basket_currency, line_sum, unit_price};
use crate::error::DbError;
use crate::pool::Db;

/// Rows in one basket at most: a script cannot grow a basket without bound.
pub const MAX_LINES: i64 = 100;
/// Units of one row at most.
pub const MAX_QUANTITY: Fixed = Fixed(10_000 * 10_000);
/// Props of a row (offer choice and the like) as JSON, in bytes at most.
pub const MAX_PROPS: usize = 2_000;
/// Guest baskets untouched for this many days are deleted.
pub const GUEST_DAYS: i64 = 30;

/// Why a product was not added.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AddError {
    #[error("the product is not found or is not active")]
    NotFound,
    #[error("the product has offers: choose an offer")]
    HasOffers,
    #[error("the product has no price")]
    NoPrice,
    #[error("the quantity must be above zero and at most {}", MAX_QUANTITY)]
    Quantity,
    #[error("the basket is full: at most {MAX_LINES} rows")]
    Full,
    #[error("row properties are too long")]
    Props,
}

/// A basket row with its current price.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Item {
    pub id: i64,
    pub element_id: i64,
    pub name: String,
    pub url: Option<String>,
    pub props: String,
    pub quantity: Fixed,
    pub delay: bool,
    /// Unit price in minor units of the basket currency; `None` — the product
    /// can no longer be bought (no price, inactive).
    pub price: Option<i64>,
    pub sum: Option<i64>,
    /// The catalog unit price before basket rules.
    pub base_price: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Basket {
    pub items: Vec<Item>,
    pub currency: String,
    /// Sum of rows ready to order (not delayed, with a price).
    pub total: i64,
    /// Number of rows ready to order.
    pub count: usize,
    /// Coupons in the basket and whether each can be used now.
    pub coupons: Vec<super::coupon::Held>,
    /// Coupons whose rules took part in the prices.
    pub applied: Vec<String>,
}

/// The owner of a guest basket by the cookie token hash; created if missing.
pub async fn guest(db: &Db, token_hash: &str) -> Result<i64, DbError> {
    sqlx::query("INSERT OR IGNORE INTO sale_fusers (token_hash) VALUES (?1)")
        .bind(token_hash)
        .execute(db.write())
        .await?;
    Ok(
        sqlx::query_scalar("SELECT id FROM sale_fusers WHERE token_hash = ?1")
            .bind(token_hash)
            .fetch_one(db.write())
            .await?,
    )
}

/// The owner of a guest basket by the cookie token hash, without creating one:
/// a page view of a visitor who never added anything costs no write.
pub async fn find_guest(db: &Db, token_hash: &str) -> Result<Option<i64>, DbError> {
    Ok(
        sqlx::query_scalar("SELECT id FROM sale_fusers WHERE token_hash = ?1")
            .bind(token_hash)
            .fetch_optional(db.read())
            .await?,
    )
}

/// The owner of a user's basket; created if missing.
pub async fn of_user(db: &Db, user: i64) -> Result<i64, DbError> {
    sqlx::query("INSERT OR IGNORE INTO sale_fusers (user_id) VALUES (?1)")
        .bind(user)
        .execute(db.write())
        .await?;
    Ok(
        sqlx::query_scalar("SELECT id FROM sale_fusers WHERE user_id = ?1")
            .bind(user)
            .fetch_one(db.write())
            .await?,
    )
}

async fn today(db: &Db) -> Result<String, DbError> {
    Ok(sqlx::query_scalar("SELECT date('now')")
        .fetch_one(db.read())
        .await?)
}

async fn touch(db: &Db, fuser: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE sale_fusers SET updated_at = datetime('now') WHERE id = ?1")
        .bind(fuser)
        .execute(db.write())
        .await?;
    Ok(())
}

fn valid_quantity(q: Fixed) -> bool {
    q.0 > 0 && q <= MAX_QUANTITY
}

/// Adds a product or offer (`CSaleBasket::Add`, `Add2Basket`). The same product
/// with the same props adds to the quantity of the existing row.
pub async fn add(
    db: &Db,
    fuser: i64,
    element: i64,
    quantity: Fixed,
    props: &str,
) -> Result<Result<i64, AddError>, DbError> {
    if !valid_quantity(quantity) {
        return Ok(Err(AddError::Quantity));
    }
    if props.len() > MAX_PROPS {
        return Ok(Err(AddError::Props));
    }
    let active: Option<bool> = sqlx::query_scalar(
        "SELECT e.active = 1 FROM elements e JOIN catalog_iblocks c ON c.iblock_id = e.iblock_id
         WHERE e.id = ?1",
    )
    .bind(element)
    .fetch_optional(db.read())
    .await?;
    if active != Some(true) {
        return Ok(Err(AddError::NotFound));
    }
    if !crate::catalog::offers_of(db, element).await?.is_empty() {
        return Ok(Err(AddError::HasOffers));
    }
    let currency = basket_currency(db).await?;
    let date = today(db).await?;
    if unit_price(db, element, quantity, &currency, &date)
        .await?
        .is_none()
    {
        return Ok(Err(AddError::NoPrice));
    }
    let existing: Option<(i64, i64)> = sqlx::query_as(
        "SELECT id, quantity_e4 FROM sale_basket WHERE fuser_id = ?1 AND element_id = ?2 AND props = ?3",
    )
    .bind(fuser)
    .bind(element)
    .bind(props)
    .fetch_optional(db.read())
    .await?;
    let id = match existing {
        Some((id, q)) => {
            let total = Fixed(q.saturating_add(quantity.0));
            if total > MAX_QUANTITY {
                return Ok(Err(AddError::Quantity));
            }
            sqlx::query(
                "UPDATE sale_basket SET quantity_e4 = ?2, delay = 0, updated_at = datetime('now')
                 WHERE id = ?1",
            )
            .bind(id)
            .bind(total.0)
            .execute(db.write())
            .await?;
            id
        }
        None => {
            let lines: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM sale_basket WHERE fuser_id = ?1")
                    .bind(fuser)
                    .fetch_one(db.read())
                    .await?;
            if lines >= MAX_LINES {
                return Ok(Err(AddError::Full));
            }
            sqlx::query_scalar(
                "INSERT INTO sale_basket (fuser_id, element_id, props, quantity_e4)
                 VALUES (?1, ?2, ?3, ?4) RETURNING id",
            )
            .bind(fuser)
            .bind(element)
            .bind(props)
            .bind(quantity.0)
            .fetch_one(db.write())
            .await?
        }
    };
    touch(db, fuser).await?;
    Ok(Ok(id))
}

/// Sets the quantity of the owner's row. `false`: no such row of this owner, or
/// the quantity is out of range.
pub async fn set_quantity(db: &Db, fuser: i64, row: i64, quantity: Fixed) -> Result<bool, DbError> {
    if !valid_quantity(quantity) {
        return Ok(false);
    }
    let done = sqlx::query(
        "UPDATE sale_basket SET quantity_e4 = ?3, updated_at = datetime('now')
         WHERE id = ?1 AND fuser_id = ?2",
    )
    .bind(row)
    .bind(fuser)
    .bind(quantity.0)
    .execute(db.write())
    .await?;
    touch(db, fuser).await?;
    Ok(done.rows_affected() == 1)
}

/// Moves the owner's row to "Delayed" or back.
pub async fn set_delay(db: &Db, fuser: i64, row: i64, delay: bool) -> Result<bool, DbError> {
    let done = sqlx::query(
        "UPDATE sale_basket SET delay = ?3, updated_at = datetime('now') WHERE id = ?1 AND fuser_id = ?2",
    )
    .bind(row)
    .bind(fuser)
    .bind(delay)
    .execute(db.write())
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Deletes the owner's row.
pub async fn remove(db: &Db, fuser: i64, row: i64) -> Result<bool, DbError> {
    let done = sqlx::query("DELETE FROM sale_basket WHERE id = ?1 AND fuser_id = ?2")
        .bind(row)
        .bind(fuser)
        .execute(db.write())
        .await?;
    Ok(done.rows_affected() == 1)
}

/// The owner's basket with current prices.
pub async fn get(db: &Db, fuser: i64) -> Result<Basket, DbError> {
    type Row = (i64, i64, String, Option<String>, String, i64, bool, bool);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT b.id, b.element_id, e.name, e.url, b.props, b.quantity_e4, b.delay, e.active = 1
         FROM sale_basket b JOIN elements e ON e.id = b.element_id
         WHERE b.fuser_id = ?1 ORDER BY b.id",
    )
    .bind(fuser)
    .fetch_all(db.read())
    .await?;
    let currency = basket_currency(db).await?;
    let date = today(db).await?;
    let mut basket = Basket {
        items: Vec::with_capacity(rows.len()),
        currency,
        total: 0,
        count: 0,
        coupons: super::coupon::held(db, fuser).await?,
        applied: Vec::new(),
    };
    for (id, element_id, name, url, props, q, delay, active) in rows {
        let quantity = Fixed(q);
        let price = if active {
            unit_price(db, element_id, quantity, &basket.currency, &date)
                .await?
                .map(|p| p.amount)
        } else {
            None
        };
        basket.items.push(Item {
            id,
            element_id,
            name,
            url,
            props,
            quantity,
            delay,
            price,
            sum: price.and_then(|p| line_sum(p, quantity)),
            base_price: price,
        });
    }
    basket.applied = super::discount::apply(db, fuser, &mut basket.items).await?;
    super::basket_price::round_items(db, &basket.currency, &mut basket.items).await?;
    for item in &basket.items {
        if let (Some(sum), false) = (item.sum, item.delay) {
            basket.total = basket.total.saturating_add(sum);
            basket.count += 1;
        }
    }
    Ok(basket)
}

/// Merges the guest basket into the user's on login: the same product with the
/// same props adds the quantities (capped by [`MAX_QUANTITY`]), other rows move.
/// The guest owner is deleted.
pub async fn merge(db: &Db, guest: i64, user: i64) -> Result<(), DbError> {
    if guest == user {
        return Ok(());
    }
    let mut tx = db.write().begin().await?;
    sqlx::query(
        "UPDATE sale_basket AS u SET
            quantity_e4 = MIN(u.quantity_e4 + g.quantity_e4, ?3),
            updated_at = datetime('now')
         FROM sale_basket AS g
         WHERE g.fuser_id = ?1 AND u.fuser_id = ?2
           AND g.element_id = u.element_id AND g.props = u.props",
    )
    .bind(guest)
    .bind(user)
    .bind(MAX_QUANTITY.0)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE OR IGNORE sale_basket SET fuser_id = ?2 WHERE fuser_id = ?1
           AND id IN (SELECT id FROM sale_basket WHERE fuser_id = ?1 ORDER BY id
                      LIMIT MAX(0, ?3 - (SELECT COUNT(*) FROM sale_basket WHERE fuser_id = ?2)))",
    )
    .bind(guest)
    .bind(user)
    .bind(MAX_LINES)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM sale_fusers WHERE id = ?1")
        .bind(guest)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Deletes guest baskets untouched for [`GUEST_DAYS`] days. Returns how many.
pub async fn purge_guests(db: &Db) -> Result<u64, DbError> {
    let done = sqlx::query(
        "DELETE FROM sale_fusers WHERE user_id IS NULL
           AND updated_at < datetime('now', '-' || ?1 || ' days')",
    )
    .bind(GUEST_DAYS)
    .execute(db.write())
    .await?;
    Ok(done.rows_affected())
}
