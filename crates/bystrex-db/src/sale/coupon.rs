//! Coupons: a code opens a basket rule with `coupon_only`. Three kinds, as in
//! Bitrix: for one basket row, for one order, reusable. The buyer enters the
//! code in the basket and sees its status.

use serde::Serialize;

use crate::error::DbError;
use crate::pool::Db;

/// Coupons in one basket at most.
pub const MAX_PER_BASKET: i64 = 10;
/// Length of a code at most.
pub const MAX_LEN: usize = 32;

/// What happened to an entered code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// No such code.
    NotFound,
    /// The code is in the basket.
    Added,
    /// The code exists but cannot be used now: inactive, out of dates, used up.
    Unusable,
    /// The basket already holds as many coupons as allowed.
    TooMany,
}

/// A random code `SL-XXXXX-XXXXXXX` over A–Z and 0–9.
pub fn generate() -> Option<String> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut buf = [0u8; 12];
    getrandom::fill(&mut buf).ok()?;
    // 252 = 7 × 36: bytes above it would skew the choice; draw again.
    let mut out = String::with_capacity(16);
    let mut pool = buf.to_vec();
    let mut i = 0;
    while out.len() < 12 {
        if i == pool.len() {
            let mut more = [0u8; 12];
            getrandom::fill(&mut more).ok()?;
            pool.extend_from_slice(&more);
        }
        let b = pool[i];
        i += 1;
        if b < 252 {
            out.push(char::from(ALPHABET[usize::from(b % 36)]));
        }
    }
    Some(format!("SL-{}-{}", &out[..5], &out[5..]))
}

/// A code as stored: trimmed, uppercase, printable ASCII, [`MAX_LEN`] at most.
pub fn normalize(code: &str) -> Option<String> {
    let code = code.trim();
    (!code.is_empty() && code.len() <= MAX_LEN && code.chars().all(|c| c.is_ascii_graphic()))
        .then(|| code.to_ascii_uppercase())
}

/// Puts a code into the owner's basket (`DiscountCouponsManager::add`).
pub async fn enter(db: &Db, fuser: i64, code: &str) -> Result<Status, DbError> {
    let Some(code) = normalize(code) else {
        return Ok(Status::NotFound);
    };
    let found: Option<(i64, bool)> = sqlx::query_as(
        "SELECT c.id, (SELECT COUNT(*) FROM sale_coupons c JOIN sale_discounts d ON d.id = c.discount_id
                        WHERE c.coupon = ?1 AND c.active = 1 AND d.active = 1
                          AND (c.active_from IS NULL OR c.active_from <= datetime('now'))
                          AND (c.active_to IS NULL OR c.active_to >= datetime('now'))
                          AND (d.active_from IS NULL OR d.active_from <= datetime('now'))
                          AND (d.active_to IS NULL OR d.active_to >= datetime('now'))
                          AND (c.max_use IS NULL OR c.used < c.max_use)) > 0
         FROM sale_coupons c WHERE c.coupon = ?1",
    )
    .bind(&code)
    .fetch_optional(db.read())
    .await?;
    let Some((id, usable)) = found else {
        return Ok(Status::NotFound);
    };
    if !usable {
        return Ok(Status::Unusable);
    }
    let held: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM sale_basket_coupons WHERE fuser_id = ?1")
            .bind(fuser)
            .fetch_one(db.read())
            .await?;
    if held >= MAX_PER_BASKET {
        return Ok(Status::TooMany);
    }
    sqlx::query("INSERT OR IGNORE INTO sale_basket_coupons (fuser_id, coupon_id) VALUES (?1, ?2)")
        .bind(fuser)
        .bind(id)
        .execute(db.write())
        .await?;
    Ok(Status::Added)
}

/// Takes a code out of the owner's basket.
pub async fn remove(db: &Db, fuser: i64, code: &str) -> Result<bool, DbError> {
    let Some(code) = normalize(code) else {
        return Ok(false);
    };
    let done = sqlx::query(
        "DELETE FROM sale_basket_coupons WHERE fuser_id = ?1
           AND coupon_id = (SELECT id FROM sale_coupons WHERE coupon = ?2)",
    )
    .bind(fuser)
    .bind(code)
    .execute(db.write())
    .await?;
    Ok(done.rows_affected() == 1)
}

/// A coupon in the basket and whether it can be used now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Held {
    pub coupon: String,
    pub kind: String,
    pub discount_id: i64,
    pub usable: bool,
}

/// The owner's coupons.
pub async fn held(db: &Db, fuser: i64) -> Result<Vec<Held>, DbError> {
    let rows: Vec<(String, String, i64, bool)> = sqlx::query_as(
        "SELECT c.coupon, c.kind, c.discount_id,
                (c.active = 1 AND d.active = 1
                 AND (c.active_from IS NULL OR c.active_from <= datetime('now'))
                 AND (c.active_to IS NULL OR c.active_to >= datetime('now'))
                 AND (d.active_from IS NULL OR d.active_from <= datetime('now'))
                 AND (d.active_to IS NULL OR d.active_to >= datetime('now'))
                 AND (c.max_use IS NULL OR c.used < c.max_use))
         FROM sale_basket_coupons b JOIN sale_coupons c ON c.id = b.coupon_id
         JOIN sale_discounts d ON d.id = c.discount_id
         WHERE b.fuser_id = ?1 ORDER BY c.coupon",
    )
    .bind(fuser)
    .fetch_all(db.read())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(coupon, kind, discount_id, usable)| Held {
            coupon,
            kind,
            discount_id,
            usable,
        })
        .collect())
}
