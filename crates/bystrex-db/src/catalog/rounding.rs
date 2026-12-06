//! Price rounding rules by price type (`b_catalog_rounding` in Bitrix). The
//! rounding itself is [`bystrex_core::money::rounding::round`].

use bystrex_core::money::rounding::{Method, RoundingRule, PRECISIONS};
use bystrex_core::money::Fixed;

use crate::error::DbError;
use crate::pool::Db;

pub(super) const SCHEMA: &str = r#"
CREATE TABLE catalog_rounding (
    id            INTEGER PRIMARY KEY,
    price_type_id INTEGER NOT NULL REFERENCES catalog_price_types(id) ON DELETE CASCADE,
    price_from    INTEGER NOT NULL DEFAULT 0,
    method        TEXT NOT NULL CHECK (method IN ('math', 'up', 'down')),
    precision_e4  INTEGER NOT NULL,
    UNIQUE (price_type_id, price_from)
);
"#;

/// The rules of a price type.
pub async fn rules_of(db: &Db, price_type: i64) -> Result<Vec<RoundingRule>, DbError> {
    let rows: Vec<(i64, String, i64)> = sqlx::query_as(
        "SELECT price_from, method, precision_e4 FROM catalog_rounding
         WHERE price_type_id = ?1 ORDER BY price_from",
    )
    .bind(price_type)
    .fetch_all(db.read())
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(from, method, precision)| {
            Some(RoundingRule {
                price_from: from,
                method: Method::parse(&method)?,
                precision: Fixed(precision),
            })
        })
        .collect())
}

/// Replaces the rules of a price type. A precision outside the allowed list,
/// a negative threshold or a repeated threshold is refused, nothing is written.
pub async fn set_rules(
    db: &Db,
    price_type: i64,
    rules: &[RoundingRule],
) -> Result<Result<(), String>, DbError> {
    for (n, r) in rules.iter().enumerate() {
        if !PRECISIONS.contains(&r.precision.0) {
            return Ok(Err(format!(
                "row {}: precision {} is not allowed",
                n + 1,
                r.precision
            )));
        }
        if r.price_from < 0 {
            return Ok(Err(format!("row {}: the threshold is negative", n + 1)));
        }
        if rules[..n].iter().any(|o| o.price_from == r.price_from) {
            return Ok(Err(format!("row {}: the threshold repeats", n + 1)));
        }
    }
    let mut tx = db.write().begin().await?;
    sqlx::query("DELETE FROM catalog_rounding WHERE price_type_id = ?1")
        .bind(price_type)
        .execute(&mut *tx)
        .await?;
    for r in rules {
        sqlx::query(
            "INSERT INTO catalog_rounding (price_type_id, price_from, method, precision_e4)
             VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(price_type)
        .bind(r.price_from)
        .bind(r.method.as_str())
        .bind(r.precision.0)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(Ok(()))
}
