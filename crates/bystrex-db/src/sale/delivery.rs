//! Delivery of an order: the service chosen at checkout, its price (added to
//! the order total), the pickup point and the term. The price is calculated by
//! the shop at placing, never taken from the form. Product weight and sides
//! (`WEIGHT` in grams, `LENGTH`/`WIDTH`/`HEIGHT` in millimetres, as in Bitrix)
//! give the parcel.

use bystrex_core::money::Fixed;

use crate::error::DbError;
use crate::pool::Db;

/// Catalog migration: product weight and sides.
pub(crate) const PRODUCT_SIZES: &str = r#"
ALTER TABLE catalog_products ADD COLUMN weight INTEGER;
ALTER TABLE catalog_products ADD COLUMN length INTEGER;
ALTER TABLE catalog_products ADD COLUMN width  INTEGER;
ALTER TABLE catalog_products ADD COLUMN height INTEGER;
"#;

/// Shop migration: delivery of an order.
pub(crate) const SCHEMA: &str = r#"
ALTER TABLE sale_orders ADD COLUMN delivery_service TEXT;
ALTER TABLE sale_orders ADD COLUMN delivery_price INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sale_orders ADD COLUMN delivery_point TEXT;
ALTER TABLE sale_orders ADD COLUMN delivery_days TEXT;
"#;

/// Shop migration: the parcel registered with the delivery service.
pub(crate) const SHIPMENT: &str = r#"
ALTER TABLE sale_orders ADD COLUMN delivery_uuid TEXT;
ALTER TABLE sale_orders ADD COLUMN delivery_number TEXT;
ALTER TABLE sale_orders ADD COLUMN delivery_status TEXT;
ALTER TABLE sale_orders ADD COLUMN delivery_zip TEXT;
"#;

/// The parcel of an order at the delivery service.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, sqlx::FromRow)]
pub struct Tracked {
    pub uuid: Option<String>,
    pub number: Option<String>,
    pub status: Option<String>,
}

pub async fn tracked(db: &Db, order: i64) -> Result<Tracked, DbError> {
    Ok(sqlx::query_as(
        "SELECT delivery_uuid AS uuid, delivery_number AS number, delivery_status AS status
         FROM sale_orders WHERE id = ?1",
    )
    .bind(order)
    .fetch_optional(db.read())
    .await?
    .unwrap_or_default())
}

/// СДЭК status codes after which a parcel does not change any more.
pub const FINAL_STATUSES: [&str; 3] = ["DELIVERED", "NOT_DELIVERED", "INVALID"];

/// Parcels still on the way whose status was last read at least `age_secs`
/// ago: `(order, uuid)`, the oldest first.
pub async fn awaiting(db: &Db, age_secs: i64, limit: i64) -> Result<Vec<(i64, String)>, DbError> {
    Ok(sqlx::query_as(
        "SELECT id, delivery_uuid FROM sale_orders
         WHERE delivery_uuid IS NOT NULL AND canceled = 0
           AND coalesce(delivery_status, '') NOT IN (?1, ?2, ?3)
           AND updated_at <= datetime('now', '-' || ?4 || ' seconds')
         ORDER BY updated_at, id LIMIT ?5",
    )
    .bind(FINAL_STATUSES[0])
    .bind(FINAL_STATUSES[1])
    .bind(FINAL_STATUSES[2])
    .bind(age_secs.max(0))
    .bind(limit)
    .fetch_all(db.read())
    .await?)
}

/// Saves the registered parcel once: `false` if the order already has one.
pub async fn set_registered(db: &Db, order: i64, uuid: &str) -> Result<bool, DbError> {
    let done = sqlx::query(
        "UPDATE sale_orders SET delivery_uuid = ?2, updated_at = datetime('now')
         WHERE id = ?1 AND delivery_uuid IS NULL",
    )
    .bind(order)
    .bind(uuid)
    .execute(db.write())
    .await?;
    Ok(done.rows_affected() == 1)
}

pub async fn set_tracking(
    db: &Db,
    order: i64,
    number: Option<&str>,
    status: Option<&str>,
) -> Result<(), DbError> {
    sqlx::query(
        "UPDATE sale_orders SET delivery_number = coalesce(?2, delivery_number),
             delivery_status = coalesce(?3, delivery_status), updated_at = datetime('now')
         WHERE id = ?1",
    )
    .bind(order)
    .bind(number)
    .bind(status)
    .execute(db.write())
    .await?;
    Ok(())
}

/// An order line for the parcel.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct ParcelLine {
    pub name: String,
    pub code: String,
    pub quantity_e4: i64,
    /// Grams per unit.
    pub weight: Option<i64>,
    /// Millimetres.
    pub length: Option<i64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    /// Unit price, minor units.
    pub price: i64,
}

pub async fn parcel_lines(db: &Db, order: i64) -> Result<Vec<ParcelLine>, DbError> {
    Ok(sqlx::query_as(
        "SELECT l.name, coalesce(e.xml_id, CAST(l.element_id AS TEXT), CAST(l.id AS TEXT)) AS code,
                l.quantity_e4, p.weight, p.length, p.width, p.height, l.price
         FROM sale_order_lines l
         LEFT JOIN elements e ON e.id = l.element_id
         LEFT JOIN catalog_products p ON p.element_id = l.element_id
         WHERE l.order_id = ?1 ORDER BY l.id",
    )
    .bind(order)
    .fetch_all(db.read())
    .await?)
}

/// Delivery chosen for an order, with the price the shop calculated.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Chosen {
    /// `cdek:136` and the like.
    pub service: String,
    /// In the basket currency, minor units.
    pub price: i64,
    pub currency: String,
    pub point: Option<String>,
    /// The recipient's postal code.
    pub zip: Option<String>,
    /// `2–4`.
    pub days: String,
}

/// The parcel of the basket rows ready to order: total weight in grams and the
/// largest sides in centimetres. Rows without a weight count `default_weight`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parcel {
    pub weight: u32,
    pub length: u32,
    pub width: u32,
    pub height: u32,
}

pub async fn parcel(db: &Db, fuser: i64, default_weight: u32) -> Result<Option<Parcel>, DbError> {
    type Row = (i64, Option<i64>, Option<i64>, Option<i64>, Option<i64>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT b.quantity_e4, p.weight, p.length, p.width, p.height
         FROM sale_basket b LEFT JOIN catalog_products p ON p.element_id = b.element_id
         WHERE b.fuser_id = ?1 AND b.delay = 0",
    )
    .bind(fuser)
    .fetch_all(db.read())
    .await?;
    if rows.is_empty() {
        return Ok(None);
    }
    let mut grams: i64 = 0;
    let (mut l, mut w, mut h) = (0_i64, 0_i64, 0_i64);
    for (q, weight, length, width, height) in rows {
        let units = (q.max(0) + Fixed::ONE.0 - 1) / Fixed::ONE.0;
        let each = weight
            .filter(|g| *g > 0)
            .unwrap_or(i64::from(default_weight));
        grams = grams.saturating_add(each.saturating_mul(units));
        l = l.max(length.unwrap_or(0));
        w = w.max(width.unwrap_or(0));
        h = h.max(height.unwrap_or(0));
    }
    let cm = |mm: i64| u32::try_from(((mm.max(0) + 9) / 10).clamp(1, 1000)).unwrap_or(1);
    Ok(Some(Parcel {
        weight: u32::try_from(grams.clamp(1, 1_000_000)).unwrap_or(1),
        length: cm(l),
        width: cm(w),
        height: cm(h),
    }))
}

/// Weight (g) and sides (mm) of a product, as in the "Trade catalog" tab.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sizes {
    pub weight: Option<i64>,
    pub length: Option<i64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
}

/// Whether the infoblock is a trade catalog; `false` without the catalog tables.
pub async fn is_catalog(db: &Db, iblock: i64) -> Result<bool, DbError> {
    let exists: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'catalog_iblocks'",
    )
    .fetch_optional(db.read())
    .await?;
    if exists.is_none() {
        return Ok(false);
    }
    Ok(
        sqlx::query_scalar::<_, i64>("SELECT 1 FROM catalog_iblocks WHERE iblock_id = ?1")
            .bind(iblock)
            .fetch_optional(db.read())
            .await?
            .is_some(),
    )
}

pub async fn sizes(db: &Db, element: i64) -> Result<Sizes, DbError> {
    type Row = (Option<i64>, Option<i64>, Option<i64>, Option<i64>);
    let row: Option<Row> = sqlx::query_as(
        "SELECT weight, length, width, height FROM catalog_products WHERE element_id = ?1",
    )
    .bind(element)
    .fetch_optional(db.read())
    .await?;
    Ok(
        row.map_or_else(Sizes::default, |(weight, length, width, height)| Sizes {
            weight,
            length,
            width,
            height,
        }),
    )
}

pub async fn set_sizes(db: &Db, element: i64, s: &Sizes) -> Result<(), DbError> {
    sqlx::query(
        "INSERT INTO catalog_products (element_id, weight, length, width, height)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(element_id) DO UPDATE SET weight = ?2, length = ?3, width = ?4, height = ?5",
    )
    .bind(element)
    .bind(s.weight)
    .bind(s.length)
    .bind(s.width)
    .bind(s.height)
    .execute(db.write())
    .await?;
    Ok(())
}
