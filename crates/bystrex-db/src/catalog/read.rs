//! Reading catalog data for the storefront, API and tests.

use bystrex_core::money::Fixed;
use serde::Serialize;

use crate::error::DbError;
use crate::pool::Db;

/// Price of a product or offer in minor units.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Price {
    pub price_type: String,
    pub quantity_from: i64,
    pub quantity_to: Option<i64>,
    pub amount: i64,
    pub currency: String,
}

/// Product fields of an element.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Product {
    /// The product the offer belongs to.
    pub parent_id: Option<i64>,
    pub quantity: Fixed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StoreAmount {
    pub store: String,
    pub quantity: Fixed,
}

/// Element prices by price type (type `xml_id`) and quantity tier.
pub async fn prices(db: &Db, element: i64) -> Result<Vec<Price>, DbError> {
    Ok(sqlx::query_as::<_, Price>(
        "SELECT COALESCE(t.xml_id, t.code) AS price_type, p.quantity_from, p.quantity_to,
                p.amount, p.currency
         FROM catalog_prices p JOIN catalog_price_types t ON t.id = p.price_type_id
         WHERE p.element_id = ?1 ORDER BY t.sort, t.id, p.quantity_from",
    )
    .bind(element)
    .fetch_all(db.read())
    .await?)
}

pub async fn product(db: &Db, element: i64) -> Result<Option<Product>, DbError> {
    let row: Option<(Option<i64>, i64)> =
        sqlx::query_as("SELECT parent_id, quantity_e4 FROM catalog_products WHERE element_id = ?1")
            .bind(element)
            .fetch_optional(db.read())
            .await?;
    Ok(row.map(|(parent_id, q)| Product {
        parent_id,
        quantity: Fixed(q),
    }))
}

pub async fn store_amounts(db: &Db, element: i64) -> Result<Vec<StoreAmount>, DbError> {
    let rows: Vec<(Option<String>, i64)> = sqlx::query_as(
        "SELECT s.xml_id, a.quantity_e4 FROM catalog_store_amounts a
         JOIN catalog_stores s ON s.id = a.store_id
         WHERE a.element_id = ?1 ORDER BY s.sort, s.id",
    )
    .bind(element)
    .fetch_all(db.read())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(store, q)| StoreAmount {
            store: store.unwrap_or_default(),
            quantity: Fixed(q),
        })
        .collect())
}

/// IDs of a product's offers in order.
pub async fn offers_of(db: &Db, product: i64) -> Result<Vec<i64>, DbError> {
    Ok(sqlx::query_scalar(
        "SELECT p.element_id FROM catalog_products p JOIN elements e ON e.id = p.element_id
         WHERE p.parent_id = ?1 ORDER BY e.sort, e.id",
    )
    .bind(product)
    .fetch_all(db.read())
    .await?)
}
