//! Orders for 1C (`type=sale`): `mode=query` takes the orders new or changed
//! since the last export and marks them as sent; `mode=success` confirms that
//! 1C has read them. Without the confirmation the next query sends them again.

use crate::{Db, DbError};

use super::order::Order;

/// Sale migration 8: the change time each order was last sent and confirmed at.
pub const SCHEMA: &str = r#"
ALTER TABLE sale_orders ADD COLUMN onec_queried TEXT;
ALTER TABLE sale_orders ADD COLUMN onec_exported TEXT;
"#;

/// An order with the 1C product id (`XML_ID`) of each line, empty when unknown.
pub struct ForExport {
    pub order: Order,
    pub codes: Vec<String>,
}

/// Orders new or changed since the last confirmed export, at most `limit`.
pub async fn query(db: &Db, limit: i64) -> Result<Vec<ForExport>, DbError> {
    let ids: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, updated_at FROM sale_orders
         WHERE onec_exported IS NULL OR updated_at > onec_exported
         ORDER BY id LIMIT ?1",
    )
    .bind(limit.clamp(1, 10_000))
    .fetch_all(db.read())
    .await?;
    let mut out = Vec::with_capacity(ids.len());
    for (id, changed) in ids {
        let Some(order) = super::order_admin::get(db, id).await? else {
            continue;
        };
        let mut codes = Vec::with_capacity(order.lines.len());
        for line in &order.lines {
            let code: Option<String> = match line.element_id {
                Some(element) => sqlx::query_scalar("SELECT xml_id FROM elements WHERE id = ?1")
                    .bind(element)
                    .fetch_optional(db.read())
                    .await?
                    .flatten(),
                None => None,
            };
            codes.push(code.unwrap_or_default());
        }
        sqlx::query("UPDATE sale_orders SET onec_queried = ?2 WHERE id = ?1")
            .bind(id)
            .bind(changed)
            .execute(db.write())
            .await?;
        out.push(ForExport { order, codes });
    }
    Ok(out)
}

/// 1C confirms the last query: the sent orders count as exported.
pub async fn success(db: &Db) -> Result<u64, DbError> {
    Ok(sqlx::query(
        "UPDATE sale_orders SET onec_exported = onec_queried, onec_queried = NULL
         WHERE onec_queried IS NOT NULL",
    )
    .execute(db.write())
    .await?
    .rows_affected())
}

/// The database time as `YYYY-MM-DDTHH:MM:SS`, UTC: the document date.
pub async fn now(db: &Db) -> Result<String, DbError> {
    Ok(
        sqlx::query_scalar("SELECT strftime('%Y-%m-%dT%H:%M:%S', 'now')")
            .fetch_one(db.read())
            .await?,
    )
}
