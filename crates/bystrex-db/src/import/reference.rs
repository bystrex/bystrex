//! Importing reference table records (the `reference_item` record, see
//! `bystrex_core::migrate_reference`). A record is recognized by its reference table and
//! external code: a repeated import updates it.

use bystrex_core::migrate_reference::ReferenceItemRecord;
use sqlx::SqliteConnection;

use super::Put;

pub(super) async fn put_item(conn: &mut SqliteConnection, r: &ReferenceItemRecord) -> Put {
    if let Some(why) = r.invalid() {
        return Ok(Err(why));
    }
    let props = serde_json::to_string(&r.props)?;
    let xml_id = r.xml_id.trim();
    let existed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM reference_items WHERE reference = ?1 AND xml_id = ?2)",
    )
    .bind(&r.reference)
    .bind(xml_id)
    .fetch_one(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO reference_items (reference, xml_id, name, sort, props, legacy_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT(reference, xml_id) DO UPDATE SET name = excluded.name, \
         sort = excluded.sort, props = excluded.props, legacy_id = excluded.legacy_id, \
         updated_at = datetime('now')",
    )
    .bind(&r.reference)
    .bind(xml_id)
    .bind(r.name.trim())
    .bind(r.sort)
    .bind(props)
    .bind(r.id)
    .execute(&mut *conn)
    .await?;
    Ok(Ok(!existed))
}
