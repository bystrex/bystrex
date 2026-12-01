//! Infoblock and section by code during import: cached lookup and creation.

use std::collections::HashMap;

use bystrex_core::schema::IblockHeader;
use sqlx::SqliteConnection;

use super::Put;
use crate::error::DbError;
use crate::iblocks::keep_legacy_id;

pub(super) async fn iblock_id(
    conn: &mut SqliteConnection,
    code: &str,
    cache: &mut HashMap<String, i64>,
) -> Result<Option<i64>, DbError> {
    if let Some(id) = cache.get(code) {
        return Ok(Some(*id));
    }
    let id: Option<i64> = sqlx::query_scalar("SELECT id FROM iblocks WHERE code = ?1")
        .bind(code)
        .fetch_optional(&mut *conn)
        .await?;
    if let Some(id) = id {
        cache.insert(code.to_owned(), id);
    }
    Ok(id)
}

/// Creates an infoblock if it does not exist and gives it the previous ID from the record.
pub(super) async fn ensure_iblock(
    conn: &mut SqliteConnection,
    header: &IblockHeader,
    cache: &mut HashMap<String, i64>,
) -> Put {
    let (id, created) = match iblock_id(conn, &header.code, cache).await? {
        Some(id) => (id, false),
        None => {
            let kind = serde_json::to_value(header.kind)?;
            let id: i64 = sqlx::query_scalar(
                "INSERT INTO iblocks (code, name, kind) VALUES (?1, ?2, ?3) RETURNING id",
            )
            .bind(&header.code)
            .bind(&header.name)
            .bind(kind.as_str().unwrap_or("content"))
            .fetch_one(&mut *conn)
            .await?;
            (id, true)
        }
    };
    let id = keep_legacy_id(conn, id, header.id).await?;
    if let Ok(id) = &id {
        cache.insert(header.code.clone(), *id);
    }
    Ok(id.map(|_| created))
}

pub(super) async fn section_id(
    conn: &mut SqliteConnection,
    iblock: i64,
    xml_id: &str,
) -> Result<Option<i64>, DbError> {
    Ok(
        sqlx::query_scalar("SELECT id FROM sections WHERE iblock_id = ?1 AND xml_id = ?2")
            .bind(iblock)
            .bind(xml_id)
            .fetch_optional(&mut *conn)
            .await?,
    )
}
