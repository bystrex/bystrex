//! "Catalog" module data: currencies, price types, warehouses, products, offers,
//! prices and stock. The tables are created only when the module is enabled
//! (`modules.catalog`), by [`ensure`].

use sqlx::SqliteConnection;

use crate::error::DbError;
use crate::pool::Db;

pub mod currency;
pub mod currency_edit;
pub mod exchange;
pub mod exchange_log;
pub mod feed;
mod read;
pub mod rounding;
pub mod verify_prices;

pub use read::{offers_of, prices, product, store_amounts, Price, Product, StoreAmount};

/// Module migrations by version. Applied in order and once.
const MIGRATIONS: &[(i64, &str)] = &[
    (1, V1),
    (2, exchange::SCHEMA),
    (3, currency::SCHEMA),
    (4, currency::RATES_BASE),
    (5, exchange_log::SCHEMA),
    (6, rounding::SCHEMA),
    (7, crate::sale::delivery::PRODUCT_SIZES),
];

const V1: &str = r#"
CREATE TABLE catalog_iblocks (
    iblock_id        INTEGER PRIMARY KEY REFERENCES iblocks(id) ON DELETE CASCADE,
    parent_iblock_id INTEGER REFERENCES iblocks(id) ON DELETE CASCADE
);
CREATE TABLE catalog_currencies (
    code    TEXT PRIMARY KEY,
    digits  INTEGER NOT NULL DEFAULT 2,
    is_base INTEGER NOT NULL DEFAULT 0,
    nominal INTEGER NOT NULL DEFAULT 1,
    rate_e4 INTEGER NOT NULL DEFAULT 10000,
    sort    INTEGER NOT NULL DEFAULT 100
) WITHOUT ROWID;
CREATE TABLE catalog_currency_rates (
    code    TEXT NOT NULL REFERENCES catalog_currencies(code) ON DELETE CASCADE,
    date    TEXT NOT NULL,
    nominal INTEGER NOT NULL,
    rate_e4 INTEGER NOT NULL,
    PRIMARY KEY (code, date)
) WITHOUT ROWID;
INSERT INTO catalog_currencies (code, is_base) VALUES ('RUB', 1);
CREATE TABLE catalog_price_types (
    id      INTEGER PRIMARY KEY,
    xml_id  TEXT UNIQUE,
    code    TEXT NOT NULL DEFAULT '',
    name    TEXT NOT NULL,
    is_base INTEGER NOT NULL DEFAULT 0,
    sort    INTEGER NOT NULL DEFAULT 100
);
CREATE TABLE catalog_stores (
    id      INTEGER PRIMARY KEY,
    xml_id  TEXT UNIQUE,
    name    TEXT NOT NULL,
    address TEXT NOT NULL DEFAULT '',
    active  INTEGER NOT NULL DEFAULT 1,
    sort    INTEGER NOT NULL DEFAULT 100
);
CREATE TABLE catalog_products (
    element_id  INTEGER PRIMARY KEY REFERENCES elements(id) ON DELETE CASCADE,
    parent_id   INTEGER REFERENCES elements(id) ON DELETE CASCADE,
    quantity_e4 INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX catalog_products_parent ON catalog_products(parent_id) WHERE parent_id IS NOT NULL;
CREATE TABLE catalog_prices (
    element_id    INTEGER NOT NULL REFERENCES elements(id) ON DELETE CASCADE,
    price_type_id INTEGER NOT NULL REFERENCES catalog_price_types(id) ON DELETE CASCADE,
    quantity_from INTEGER NOT NULL DEFAULT 0,
    quantity_to   INTEGER,
    amount        INTEGER NOT NULL,
    currency      TEXT NOT NULL,
    PRIMARY KEY (element_id, price_type_id, quantity_from)
) WITHOUT ROWID;
CREATE TABLE catalog_store_amounts (
    element_id  INTEGER NOT NULL REFERENCES elements(id) ON DELETE CASCADE,
    store_id    INTEGER NOT NULL REFERENCES catalog_stores(id) ON DELETE CASCADE,
    quantity_e4 INTEGER NOT NULL,
    PRIMARY KEY (element_id, store_id)
) WITHOUT ROWID;
"#;

/// Creates and updates the module tables. A repeated call changes nothing.
pub async fn ensure(db: &Db) -> Result<(), DbError> {
    crate::migrations::apply_module(db, "catalog", MIGRATIONS).await
}

/// The module tables already exist in the database.
pub async fn installed(db: &Db) -> Result<bool, DbError> {
    let n: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'catalog_products'",
    )
    .fetch_one(db.read())
    .await?;
    Ok(n > 0)
}

/// Marks an infoblock as a trade catalog; `parent` is the products infoblock for
/// an offers infoblock.
pub(crate) async fn mark_iblock(
    conn: &mut SqliteConnection,
    iblock: i64,
    parent: Option<i64>,
) -> Result<(), DbError> {
    let sql = if parent.is_some() {
        "INSERT INTO catalog_iblocks (iblock_id, parent_iblock_id) VALUES (?1, ?2)
         ON CONFLICT(iblock_id) DO UPDATE SET parent_iblock_id = excluded.parent_iblock_id"
    } else {
        "INSERT OR IGNORE INTO catalog_iblocks (iblock_id, parent_iblock_id) VALUES (?1, ?2)"
    };
    sqlx::query(sql)
        .bind(iblock)
        .bind(parent)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// Rates written before being tied to a base go to the current base.
    #[tokio::test]
    async fn old_rates_get_current_base() {
        let db = Db::memory().await.unwrap();
        crate::migrations::apply_module(&db, "catalog", &MIGRATIONS[..3])
            .await
            .unwrap();
        sqlx::raw_sql(
            "INSERT INTO catalog_currencies (code, rate_e4) VALUES ('USD', 905000);
             INSERT INTO catalog_currency_rates (code, date, nominal, rate_e4)
             VALUES ('USD', '2026-11-01', 1, 921000);",
        )
        .execute(db.write())
        .await
        .unwrap();
        ensure(&db).await.unwrap();
        let base: String = sqlx::query_scalar("SELECT base FROM catalog_currency_rates")
            .fetch_one(db.read())
            .await
            .unwrap();
        assert_eq!(base, "RUB");
        let usd = currency::get(&db, "USD").await.unwrap().unwrap();
        let rate = currency::rate_on(&db, &usd, "2026-11-05").await.unwrap();
        assert_eq!(rate.rate.0, 921_000);
    }
}
