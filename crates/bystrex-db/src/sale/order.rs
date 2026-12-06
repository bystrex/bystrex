//! Orders: checkout from the basket (`CSaleOrder::DoSaveOrder` in Bitrix terms),
//! reading an order of its owner, cancelling.
//!
//! Checkout takes the rows ready to order (not delayed) with their current
//! prices, copies them with name and price into the order and removes them from
//! the basket, all in one transaction. A row without a price stops checkout:
//! the buyer sees the basket again instead of an order with a missing product.

use bystrex_core::money::Fixed;
use serde::Serialize;

use super::basket;
use crate::error::DbError;
use crate::pool::Db;

/// Field lengths at most, in characters.
pub const MAX_NAME: usize = 200;
pub const MAX_EMAIL: usize = 254;
pub const MAX_PHONE: usize = 40;
pub const MAX_ADDRESS: usize = 1_000;
pub const MAX_COMMENT: usize = 2_000;

/// Buyer fields of the checkout form.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Buyer {
    pub name: String,
    pub email: String,
    pub phone: String,
    pub address: String,
    pub comment: String,
}

/// Why an order was not placed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OrderError {
    #[error("the basket is empty")]
    Empty,
    #[error("a product in the basket can no longer be bought: {0}")]
    Unavailable(String),
    #[error("the {0} field is required")]
    Required(&'static str),
    #[error("the {0} field is too long")]
    TooLong(&'static str),
    #[error("the email address is not valid")]
    Email,
    #[error("the delivery cannot be calculated: {0}")]
    Delivery(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OrderLine {
    pub element_id: Option<i64>,
    pub name: String,
    pub props: String,
    pub price: i64,
    pub quantity: Fixed,
    pub sum: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Order {
    pub id: i64,
    pub status: String,
    pub currency: String,
    pub price: i64,
    pub paid: bool,
    pub canceled: bool,
    pub name: String,
    pub email: String,
    pub phone: String,
    pub address: String,
    pub comment: String,
    pub created_at: String,
    pub lines: Vec<OrderLine>,
    /// The delivery; its price is included in `price`.
    pub delivery: Option<super::delivery::Chosen>,
}

fn has_control(s: &str, allow_newline: bool) -> bool {
    s.chars()
        .any(|c| c.is_control() && !(allow_newline && (c == '\n' || c == '\r' || c == '\t')))
}

/// Trims the fields and checks them.
pub fn check(buyer: &Buyer) -> Result<Buyer, OrderError> {
    let b = Buyer {
        name: buyer.name.trim().to_owned(),
        email: buyer.email.trim().to_owned(),
        phone: buyer.phone.trim().to_owned(),
        address: buyer.address.trim().to_owned(),
        comment: buyer.comment.trim().to_owned(),
    };
    for (field, value, max, multiline) in [
        ("name", &b.name, MAX_NAME, false),
        ("email", &b.email, MAX_EMAIL, false),
        ("phone", &b.phone, MAX_PHONE, false),
        ("address", &b.address, MAX_ADDRESS, true),
        ("comment", &b.comment, MAX_COMMENT, true),
    ] {
        if value.chars().count() > max || has_control(value, multiline) {
            return Err(OrderError::TooLong(field));
        }
    }
    if b.name.is_empty() {
        return Err(OrderError::Required("name"));
    }
    if b.email.is_empty() {
        return Err(OrderError::Required("email"));
    }
    let valid = b.email.split_once('@').is_some_and(|(local, domain)| {
        !local.is_empty()
            && domain.contains('.')
            && !domain.starts_with('.')
            && !domain.ends_with('.')
            && !b.email.contains(char::is_whitespace)
            && b.email.matches('@').count() == 1
    });
    if !valid {
        return Err(OrderError::Email);
    }
    Ok(b)
}

/// Places an order from the owner's basket. Returns the order id.
pub async fn place(
    db: &Db,
    fuser: i64,
    user: Option<i64>,
    buyer: &Buyer,
) -> Result<Result<i64, OrderError>, DbError> {
    place_with(db, fuser, user, buyer, None).await
}

/// Places an order with a delivery the shop calculated; its price is added
/// to the order total and must be in the basket currency.
pub async fn place_with(
    db: &Db,
    fuser: i64,
    user: Option<i64>,
    buyer: &Buyer,
    delivery: Option<&super::delivery::Chosen>,
) -> Result<Result<i64, OrderError>, DbError> {
    let buyer = match check(buyer) {
        Ok(b) => b,
        Err(e) => return Ok(Err(e)),
    };
    let current = basket::get(db, fuser).await?;
    let ready: Vec<_> = current.items.iter().filter(|i| !i.delay).collect();
    if ready.is_empty() {
        return Ok(Err(OrderError::Empty));
    }
    if let Some(item) = ready.iter().find(|i| i.sum.is_none()) {
        return Ok(Err(OrderError::Unavailable(item.name.clone())));
    }
    let fmt = |amount: i64| crate::catalog::currency::format_price(db, amount, &current.currency);
    let mut list = String::new();
    for item in &ready {
        let (Some(price), Some(sum)) = (item.price, item.sum) else {
            continue;
        };
        list.push_str(&format!(
            "{} — {} × {} = {}\n",
            item.name,
            item.quantity,
            fmt(price).await?,
            fmt(sum).await?
        ));
    }
    let shipping = delivery.map_or(0, |d| d.price);
    if let Some(d) = delivery {
        if d.currency != current.currency || d.price < 0 {
            return Ok(Err(OrderError::Delivery("another currency".into())));
        }
        list.push_str(&format!("Delivery: {}\n", fmt(d.price).await?));
    }
    let price = current.total.saturating_add(shipping);
    let total = fmt(price).await?;
    let mut tx = db.write().begin().await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO sale_orders (fuser_id, user_id, currency, price, name, email, phone, address, comment,
             delivery_service, delivery_price, delivery_point, delivery_days, delivery_zip)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14) RETURNING id",
    )
    .bind(fuser)
    .bind(user)
    .bind(&current.currency)
    .bind(price)
    .bind(&buyer.name)
    .bind(&buyer.email)
    .bind(&buyer.phone)
    .bind(&buyer.address)
    .bind(&buyer.comment)
    .bind(delivery.map(|d| d.service.as_str()))
    .bind(shipping)
    .bind(delivery.and_then(|d| d.point.as_deref()))
    .bind(delivery.map(|d| d.days.as_str()))
    .bind(delivery.and_then(|d| d.zip.as_deref()))
    .fetch_one(&mut *tx)
    .await?;
    for item in &ready {
        let (Some(price), Some(sum)) = (item.price, item.sum) else {
            continue;
        };
        sqlx::query(
            "INSERT INTO sale_order_lines (order_id, element_id, name, props, price, quantity_e4, sum)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )
        .bind(id)
        .bind(item.element_id)
        .bind(&item.name)
        .bind(&item.props)
        .bind(price)
        .bind(item.quantity.0)
        .bind(sum)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM sale_basket WHERE id = ?1 AND fuser_id = ?2")
            .bind(item.id)
            .bind(fuser)
            .execute(&mut *tx)
            .await?;
    }
    // Coupons that took part count one use; the basket starts without coupons.
    for code in &current.applied {
        sqlx::query("UPDATE sale_coupons SET used = used + 1 WHERE coupon = ?1")
            .bind(code)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("DELETE FROM sale_basket_coupons WHERE fuser_id = ?1")
        .bind(fuser)
        .execute(&mut *tx)
        .await?;
    let date: String = sqlx::query_scalar("SELECT created_at FROM sale_orders WHERE id = ?1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    let mut fields = bystrex_core::mail::Fields::new();
    for (key, value) in [
        ("ORDER_ID", id.to_string()),
        ("ORDER_DATE", date),
        ("ORDER_USER", buyer.name.clone()),
        ("PRICE", total),
        ("EMAIL", buyer.email.clone()),
        ("ORDER_LIST", list),
    ] {
        fields.insert(key.to_owned(), value.into());
    }
    crate::mail::send(&mut *tx, "SALE_NEW_ORDER", &fields).await?;
    tx.commit().await?;
    crate::webhooks::delivery::order_event(db, "order.created", id).await?;
    Ok(Ok(id))
}

/// A full order row: the 16 first columns and the postal code (tuples decode 16 at most).
struct OrderRowZip {
    order: OrderRow,
    zip: Option<String>,
}

impl<'r> sqlx::FromRow<'r, sqlx::sqlite::SqliteRow> for OrderRowZip {
    fn from_row(row: &'r sqlx::sqlite::SqliteRow) -> Result<Self, sqlx::Error> {
        use sqlx::Row;
        Ok(Self {
            order: <OrderRow as sqlx::FromRow<'r, sqlx::sqlite::SqliteRow>>::from_row(row)?,
            zip: row.try_get(16)?,
        })
    }
}

type OrderRow = (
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
    String,
    String,
    Option<String>,
    i64,
    Option<String>,
    Option<String>,
);

/// An order of the owner: a guest sees only orders placed from their basket.
pub async fn of_owner(db: &Db, fuser: i64, id: i64) -> Result<Option<Order>, DbError> {
    load(db, id, Some(fuser)).await
}

/// An order by id; with `fuser`, only if it belongs to that owner.
pub(crate) async fn load(db: &Db, id: i64, fuser: Option<i64>) -> Result<Option<Order>, DbError> {
    let row: Option<(OrderRow, Option<String>)> = sqlx::query_as::<_, OrderRowZip>(
        "SELECT id, status, currency, price, paid, canceled, name, email, phone, address, comment, created_at,
                delivery_service, delivery_price, delivery_point, delivery_days, delivery_zip
         FROM sale_orders WHERE id = ?1 AND (?2 IS NULL OR fuser_id = ?2)",
    )
    .bind(id)
    .bind(fuser)
    .fetch_optional(db.read())
    .await?
    .map(|w| (w.order, w.zip));
    let Some((r, zip)) = row else {
        return Ok(None);
    };
    let lines: Vec<(Option<i64>, String, String, i64, i64, i64)> = sqlx::query_as(
        "SELECT element_id, name, props, price, quantity_e4, sum FROM sale_order_lines
         WHERE order_id = ?1 ORDER BY id",
    )
    .bind(id)
    .fetch_all(db.read())
    .await?;
    Ok(Some(Order {
        id: r.0,
        status: r.1,
        currency: r.2.clone(),
        price: r.3,
        paid: r.4,
        canceled: r.5,
        name: r.6,
        email: r.7,
        phone: r.8,
        address: r.9,
        comment: r.10,
        delivery: r.12.map(|service| super::delivery::Chosen {
            service,
            price: r.13,
            currency: r.2.clone(),
            point: r.14,
            days: r.15.unwrap_or_default(),
            zip: zip.clone(),
        }),
        created_at: r.11,
        lines: lines
            .into_iter()
            .map(|(element_id, name, props, price, q, sum)| OrderLine {
                element_id,
                name,
                props,
                price,
                quantity: Fixed(q),
                sum,
            })
            .collect(),
    }))
}

/// Cancels an unpaid order of the owner (`CSaleOrder::CancelOrder`).
pub async fn cancel(db: &Db, fuser: i64, id: i64) -> Result<bool, DbError> {
    let done = sqlx::query(
        "UPDATE sale_orders SET canceled = 1, updated_at = datetime('now')
         WHERE id = ?1 AND fuser_id = ?2 AND paid = 0 AND canceled = 0",
    )
    .bind(id)
    .bind(fuser)
    .execute(db.write())
    .await?;
    if done.rows_affected() == 1 {
        crate::webhooks::delivery::order_event(db, "order.canceled", id).await?;
    }
    Ok(done.rows_affected() == 1)
}
