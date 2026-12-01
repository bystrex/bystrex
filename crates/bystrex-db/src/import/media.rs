//! Importing a file description from the previous site.

use bystrex_core::migrate::MediaRecord;
use sqlx::SqliteConnection;

use crate::error::DbError;

/// A previous site file description in the media library under its previous ID.
pub(super) async fn put_media(
    conn: &mut SqliteConnection,
    m: &MediaRecord,
) -> Result<Result<bool, String>, DbError> {
    let path = m.path.trim_start_matches('/');
    let path = path.strip_prefix("upload/").unwrap_or(path);
    if m.id <= 0 || path.is_empty() || path.split('/').any(|p| p == ".." || p.is_empty()) {
        return Ok(Err(format!("invalid path \"{}\" or ID", m.path)));
    }
    let name = m
        .name
        .clone()
        .unwrap_or_else(|| path.rsplit('/').next().unwrap_or(path).to_owned());
    // The type comes from the extension, as the server will serve it; `mime` from the file does not override it.
    let mime = bystrex_core::media::mime_for(path).to_owned();
    let kind = bystrex_core::media::kind_for(&mime);
    let existed: Option<i64> = sqlx::query_scalar("SELECT id FROM media_items WHERE id = ?1")
        .bind(m.id)
        .fetch_optional(&mut *conn)
        .await?;
    sqlx::query(
        "INSERT INTO media_items (id, name, path, sha256, size, mime, kind, width, height, description)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(id) DO UPDATE SET name = excluded.name, path = excluded.path,
            sha256 = excluded.sha256, size = excluded.size, mime = excluded.mime,
            kind = excluded.kind, width = excluded.width, height = excluded.height,
            description = excluded.description",
    )
    .bind(m.id)
    .bind(&name)
    .bind(path)
    .bind(m.sha256.as_deref().unwrap_or(""))
    .bind(m.size.unwrap_or(0))
    .bind(&mime)
    .bind(kind)
    .bind(m.width)
    .bind(m.height)
    .bind(m.description.as_deref().unwrap_or(""))
    .execute(&mut *conn)
    .await?;
    Ok(Ok(existed.is_none()))
}
