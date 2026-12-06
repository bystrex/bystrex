//! Data of the YML feed: categories and offers read page by page, so the feed
//! of a large catalog is written without holding it in memory. An offer is an
//! active element with a price of the base type (the lowest quantity tier),
//! converted to the base currency by today's rate.

use crate::error::DbError;
use crate::pool::Db;

/// Offers per page.
pub const PAGE: i64 = 500;

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Category {
    pub id: i64,
    pub parent_id: Option<i64>,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub id: i64,
    /// The product of a trade offer (`group_id`).
    pub group_id: Option<i64>,
    pub name: String,
    pub url: Option<String>,
    pub category_id: Option<i64>,
    /// Minor units of the base currency.
    pub price: i64,
    pub available: bool,
    pub description: Option<String>,
}

/// Active sections of infoblocks that have priced elements.
pub async fn categories(db: &Db) -> Result<Vec<Category>, DbError> {
    Ok(sqlx::query_as(
        "SELECT s.id, s.parent_id, s.name FROM sections s
         WHERE s.active = 1 AND s.iblock_id IN (
             SELECT DISTINCT e.iblock_id FROM elements e
             JOIN catalog_prices p ON p.element_id = e.id)
         ORDER BY s.id",
    )
    .fetch_all(db.read())
    .await?)
}

/// The next page of offers after element `after`, by id, and the id to read
/// the page after it from; `None` after the last page.
pub async fn offers(db: &Db, base: &str, after: i64) -> Result<(Vec<Offer>, Option<i64>), DbError> {
    let price_type: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM catalog_price_types ORDER BY is_base DESC, sort, id LIMIT 1",
    )
    .fetch_optional(db.read())
    .await?;
    let Some(price_type) = price_type else {
        return Ok((Vec::new(), None));
    };
    let date: String = sqlx::query_scalar("SELECT date('now')")
        .fetch_one(db.read())
        .await?;
    type Row = (
        i64,
        Option<i64>,
        String,
        Option<String>,
        Option<String>,
        Option<i64>,
        i64,
        String,
        Option<i64>,
        Option<String>,
    );
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT e.id, cp.parent_id, e.name, e.url, pe.url, coalesce(e.section_id, pe.section_id),
                p.amount, p.currency, cp.quantity_e4, e.preview_text
         FROM elements e
         JOIN catalog_prices p ON p.element_id = e.id AND p.price_type_id = ?2
              AND p.quantity_from = (SELECT min(quantity_from) FROM catalog_prices
                                     WHERE element_id = e.id AND price_type_id = ?2)
         LEFT JOIN catalog_products cp ON cp.element_id = e.id
         LEFT JOIN elements pe ON pe.id = cp.parent_id
         WHERE e.id > ?1 AND e.active = 1 AND (pe.id IS NULL OR pe.active = 1)
         ORDER BY e.id LIMIT ?3",
    )
    .bind(after)
    .bind(price_type)
    .bind(PAGE)
    .fetch_all(db.read())
    .await?;
    let next = (rows.len() == usize::try_from(PAGE).unwrap_or(usize::MAX))
        .then(|| rows.last().map(|r| r.0))
        .flatten();
    let mut out = Vec::with_capacity(rows.len());
    for (id, group_id, name, url, parent_url, category_id, amount, currency, q, text) in rows {
        let Some(price) = super::currency::convert(db, amount, &currency, base, &date).await?
        else {
            continue;
        };
        out.push(Offer {
            id,
            group_id,
            name,
            url: url.or(parent_url),
            category_id,
            price,
            // Without stock accounting a product is available.
            available: q.is_none_or(|q| q > 0),
            description: text.filter(|t| !t.trim().is_empty()),
        });
    }
    Ok((out, next))
}

/// The feed date: now, in ISO 8601 with the UTC offset.
pub async fn date(db: &Db) -> Result<String, DbError> {
    Ok(
        sqlx::query_scalar("SELECT strftime('%Y-%m-%dT%H:%M:%S+00:00', 'now')")
            .fetch_one(db.read())
            .await?,
    )
}
