//! The `delete` record: deleting an element, section or reference record when
//! syncing changes.
//! If the object is already gone it is not an error: a repeated sync is idempotent.

use std::collections::HashMap;

use bystrex_core::migrate::{DeleteEntity, DeleteRecord};
use sqlx::SqliteConnection;

use super::{iblock_id, section_id, Put};
use crate::paths::{KIND_ELEMENT, KIND_SECTION};

/// `Ok(true)` means the object was deleted, `Ok(false)` that it never existed.
pub(super) async fn apply(
    conn: &mut SqliteConnection,
    target: &DeleteRecord,
    iblocks: &mut HashMap<String, i64>,
) -> Put {
    if target.entity == DeleteEntity::ReferenceItem {
        return reference_item(conn, &target.reference, &target.xml_id).await;
    }
    let Some(iblock) = iblock_id(conn, &target.iblock, iblocks).await? else {
        return Ok(Err(format!("infoblock \"{}\" not found", target.iblock)));
    };
    match target.entity {
        DeleteEntity::Element => element(conn, iblock, &target.xml_id).await,
        DeleteEntity::Section => section(conn, iblock, &target.xml_id).await,
        DeleteEntity::ReferenceItem => Ok(Ok(false)),
    }
}

async fn reference_item(conn: &mut SqliteConnection, reference: &str, xml_id: &str) -> Put {
    if !bystrex_core::schema::is_code(reference) {
        return Ok(Err(format!(
            "invalid reference table code \"{}\"",
            reference.escape_debug()
        )));
    }
    let done = sqlx::query("DELETE FROM reference_items WHERE reference = ?1 AND xml_id = ?2")
        .bind(reference)
        .bind(xml_id.trim())
        .execute(&mut *conn)
        .await?;
    Ok(Ok(done.rows_affected() > 0))
}

async fn element(conn: &mut SqliteConnection, iblock: i64, xml_id: &str) -> Put {
    let id: Option<i64> =
        sqlx::query_scalar("SELECT id FROM elements WHERE iblock_id = ?1 AND xml_id = ?2")
            .bind(iblock)
            .bind(xml_id)
            .fetch_optional(&mut *conn)
            .await?;
    let Some(id) = id else {
        return Ok(Ok(false));
    };
    sqlx::query("DELETE FROM legacy_paths WHERE kind = ?1 AND entity_id = ?2")
        .bind(KIND_ELEMENT)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    // Section links, prices and stock are deleted by cascade.
    sqlx::query("DELETE FROM elements WHERE id = ?1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(Ok(true))
}

/// A section is deleted together with its subsections, as on the previous site. Elements
/// stay: their deletions come as separate records, and an element that
/// was also in another section moves to it.
async fn section(conn: &mut SqliteConnection, iblock: i64, xml_id: &str) -> Put {
    let Some(id) = section_id(conn, iblock, xml_id).await? else {
        return Ok(Ok(false));
    };
    let tree: Vec<i64> = sqlx::query_scalar(
        "WITH RECURSIVE tree(id) AS (SELECT ?1 \
           UNION SELECT s.id FROM sections s JOIN tree t ON s.parent_id = t.id) \
         SELECT id FROM tree",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    let list = serde_json::to_string(&tree)?;
    sqlx::query(
        "DELETE FROM legacy_paths WHERE kind = ?2 \
         AND entity_id IN (SELECT value FROM json_each(?1))",
    )
    .bind(&list)
    .bind(KIND_SECTION)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "DELETE FROM sections WHERE iblock_id = ?2 AND id IN (SELECT value FROM json_each(?1))",
    )
    .bind(&list)
    .bind(iblock)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "UPDATE elements SET section_id = \
           (SELECT MIN(section_id) FROM element_sections WHERE element_id = elements.id) \
         WHERE iblock_id = ?1 AND section_id IS NULL",
    )
    .bind(iblock)
    .execute(&mut *conn)
    .await?;
    Ok(Ok(true))
}
