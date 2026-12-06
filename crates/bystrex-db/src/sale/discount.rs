//! Basket rules from the database applied to basket rows. The order, actions
//! and stop flag are in [`bystrex_core::money::discount`]; here — which rules
//! hold for this basket: active, within dates, the minimal sum, a coupon.
//!
//! A rule touches every row ready to order; a coupon "for one row" opens the
//! rule only for the first such row.

use bystrex_core::money::discount::{self, Action, Line, Rule};
use serde::Serialize;
use sqlx::FromRow;

use super::coupon;
use super::Item;
use crate::error::DbError;
use crate::pool::Db;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct Discount {
    pub id: i64,
    pub name: String,
    pub active: bool,
    pub priority: i64,
    pub sort: i64,
    pub last: bool,
    pub action: String,
    pub value: i64,
    pub to_zero: bool,
    pub max_unit: Option<i64>,
    pub min_total: Option<i64>,
    pub active_from: Option<String>,
    pub active_to: Option<String>,
    pub coupon_only: bool,
}

impl Discount {
    pub fn action(&self) -> Option<Action> {
        Some(match self.action.as_str() {
            "percent" => Action::Percent(self.value),
            "per_unit" => Action::PerUnit {
                amount: self.value,
                to_zero: self.to_zero,
            },
            "per_set" => Action::PerSet(self.value),
            "set_price" => Action::SetPrice(self.value),
            "markup" => Action::Markup(self.value),
            "markup_unit" => Action::MarkupUnit(self.value),
            _ => return None,
        })
    }
}

/// A new rule; returns its id.
pub async fn add(db: &Db, d: &Discount) -> Result<i64, DbError> {
    if d.action().is_none() {
        return Err(DbError::InvalidArgument(format!(
            "unknown rule action {}",
            d.action
        )));
    }
    Ok(sqlx::query_scalar(
        "INSERT INTO sale_discounts (name, active, priority, sort, last, action, value, to_zero,
             max_unit, min_total, active_from, active_to, coupon_only)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) RETURNING id",
    )
    .bind(&d.name)
    .bind(d.active)
    .bind(d.priority)
    .bind(d.sort)
    .bind(d.last)
    .bind(&d.action)
    .bind(d.value)
    .bind(d.to_zero)
    .bind(d.max_unit)
    .bind(d.min_total)
    .bind(&d.active_from)
    .bind(&d.active_to)
    .bind(d.coupon_only)
    .fetch_one(db.write())
    .await?)
}

/// A coupon of a rule: `kind` is `position`, `order` or `multi`.
pub async fn add_coupon(
    db: &Db,
    discount: i64,
    code: &str,
    kind: &str,
    max_use: Option<i64>,
) -> Result<i64, DbError> {
    Ok(sqlx::query_scalar(
        "INSERT INTO sale_coupons (discount_id, coupon, kind, max_use) VALUES (?1, upper(?2), ?3, ?4)
         RETURNING id",
    )
    .bind(discount)
    .bind(code)
    .bind(kind)
    .bind(max_use)
    .fetch_one(db.write())
    .await?)
}

/// Rules active now.
async fn current(db: &Db) -> Result<Vec<Discount>, DbError> {
    Ok(sqlx::query_as(
        "SELECT id, name, active, priority, sort, last, action, value, to_zero, max_unit, min_total,
                active_from, active_to, coupon_only
         FROM sale_discounts WHERE active = 1
           AND (active_from IS NULL OR active_from <= datetime('now'))
           AND (active_to IS NULL OR active_to >= datetime('now'))",
    )
    .fetch_all(db.read())
    .await?)
}

/// Applies the rules to the rows ready to order: `price` and `sum` become the
/// discounted ones, `base_price` keeps the catalog price. Returns the coupons
/// that took part.
pub(crate) async fn apply(db: &Db, fuser: i64, items: &mut [Item]) -> Result<Vec<String>, DbError> {
    let ready: Vec<usize> = (0..items.len())
        .filter(|&i| !items[i].delay && items[i].price.is_some())
        .collect();
    if ready.is_empty() {
        return Ok(Vec::new());
    }
    let lines: Vec<Line> = ready
        .iter()
        .map(|&i| Line {
            price: items[i].price.unwrap_or(0),
            quantity: items[i].quantity,
        })
        .collect();
    let total: i64 = ready.iter().filter_map(|&i| items[i].sum).sum();
    let held = coupon::held(db, fuser).await?;
    let mut rules = Vec::new();
    let mut used = Vec::new();
    for d in current(db).await? {
        let Some(action) = d.action() else { continue };
        if d.min_total.is_some_and(|min| total < min) {
            continue;
        }
        let mut touched = vec![true; lines.len()];
        if d.coupon_only {
            let Some(c) = held.iter().find(|c| c.usable && c.discount_id == d.id) else {
                continue;
            };
            if c.kind == "position" {
                touched = (0..lines.len()).map(|n| n == 0).collect();
            }
            used.push(c.coupon.clone());
        }
        let rule = Rule {
            action,
            limit: d.max_unit,
            priority: d.priority,
            sort: d.sort,
            last: d.last,
        };
        rules.push((rule, touched));
    }
    if rules.is_empty() {
        return Ok(Vec::new());
    }
    let (prices, _) = discount::run(&lines, rules);
    for (&i, price) in ready.iter().zip(prices) {
        let item = &mut items[i];
        item.price = Some(price);
        item.sum = super::basket_price::line_sum(price, item.quantity);
    }
    Ok(used)
}

/// All rules for the admin list: priority descending, then sort.
pub async fn list(db: &Db) -> Result<Vec<Discount>, DbError> {
    Ok(sqlx::query_as(
        "SELECT id, name, active, priority, sort, last, action, value, to_zero, max_unit,
                min_total, active_from, active_to, coupon_only
         FROM sale_discounts ORDER BY priority DESC, sort, id",
    )
    .fetch_all(db.read())
    .await?)
}

pub async fn get(db: &Db, id: i64) -> Result<Option<Discount>, DbError> {
    Ok(sqlx::query_as(
        "SELECT id, name, active, priority, sort, last, action, value, to_zero, max_unit,
                min_total, active_from, active_to, coupon_only
         FROM sale_discounts WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(db.read())
    .await?)
}

/// Checks a rule from a form: errors as text, nothing is written.
pub fn check(d: &Discount) -> Vec<String> {
    let mut errors = Vec::new();
    if d.name.trim().is_empty() || d.name.chars().count() > 255 {
        errors.push("The name is required, 255 characters at most.".to_owned());
    }
    match d.action() {
        None => errors.push("Unknown action.".to_owned()),
        Some(Action::Percent(p)) if !(0..=100 * discount::PERCENT).contains(&p) => {
            errors.push("A discount percentage is from 0 to 100.".to_owned());
        }
        Some(_) if d.value < 0 => errors.push("The value cannot be negative.".to_owned()),
        Some(_) => {}
    }
    if d.max_unit.is_some_and(|v| v < 0) || d.min_total.is_some_and(|v| v < 0) {
        errors.push("Limits cannot be negative.".to_owned());
    }
    for date in [&d.active_from, &d.active_to].into_iter().flatten() {
        if !is_datetime(date) {
            errors.push(format!(
                "\"{date}\" is not a date like 2026-12-31 23:59:59."
            ));
        }
    }
    errors
}

/// `YYYY-MM-DD` or `YYYY-MM-DD HH:MM:SS`, digits where digits are expected.
fn is_datetime(s: &str) -> bool {
    let b = s.as_bytes();
    let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    let date = b.len() >= 10
        && (0..10).all(|i| {
            if i == 4 || i == 7 {
                b[i] == b'-'
            } else {
                digit(i)
            }
        });
    date && (b.len() == 10
        || (b.len() == 19
            && b[10] == b' '
            && (11..19).all(|i| {
                if i == 13 || i == 16 {
                    b[i] == b':'
                } else {
                    digit(i)
                }
            })))
}

/// Updates a rule. `false`: no such rule.
pub async fn update(db: &Db, d: &Discount) -> Result<bool, DbError> {
    let done = sqlx::query(
        "UPDATE sale_discounts SET name = ?2, active = ?3, priority = ?4, sort = ?5, last = ?6,
             action = ?7, value = ?8, to_zero = ?9, max_unit = ?10, min_total = ?11,
             active_from = ?12, active_to = ?13, coupon_only = ?14
         WHERE id = ?1",
    )
    .bind(d.id)
    .bind(&d.name)
    .bind(d.active)
    .bind(d.priority)
    .bind(d.sort)
    .bind(d.last)
    .bind(&d.action)
    .bind(d.value)
    .bind(d.to_zero)
    .bind(d.max_unit)
    .bind(d.min_total)
    .bind(&d.active_from)
    .bind(&d.active_to)
    .bind(d.coupon_only)
    .execute(db.write())
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Deletes a rule with its coupons.
pub async fn delete(db: &Db, id: i64) -> Result<bool, DbError> {
    let done = sqlx::query("DELETE FROM sale_discounts WHERE id = ?1")
        .bind(id)
        .execute(db.write())
        .await?;
    Ok(done.rows_affected() == 1)
}

/// A coupon row for the admin list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct CouponRow {
    pub id: i64,
    pub coupon: String,
    pub kind: String,
    pub active: bool,
    pub max_use: Option<i64>,
    pub used: i64,
}

pub async fn coupons_of(db: &Db, discount: i64) -> Result<Vec<CouponRow>, DbError> {
    Ok(sqlx::query_as(
        "SELECT id, coupon, kind, active, max_use, used FROM sale_coupons
         WHERE discount_id = ?1 ORDER BY id",
    )
    .bind(discount)
    .fetch_all(db.read())
    .await?)
}

/// Deletes a coupon of the rule.
pub async fn delete_coupon(db: &Db, discount: i64, id: i64) -> Result<bool, DbError> {
    let done = sqlx::query("DELETE FROM sale_coupons WHERE id = ?1 AND discount_id = ?2")
        .bind(id)
        .bind(discount)
        .execute(db.write())
        .await?;
    Ok(done.rows_affected() == 1)
}

/// Whether a coupon code is taken.
pub async fn coupon_exists(db: &Db, code: &str) -> Result<bool, DbError> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sale_coupons WHERE coupon = upper(?1))")
            .bind(code)
            .fetch_one(db.read())
            .await?,
    )
}
