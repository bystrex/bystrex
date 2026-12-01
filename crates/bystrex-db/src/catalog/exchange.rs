//! 1C exchange: sessions, converter state and deactivating whatever is missing
//! from a full export. The protocol is in `bystrex-1c` and the admin handler.

use crate::error::DbError;
use crate::pool::Db;

pub(super) const SCHEMA: &str = r#"
CREATE TABLE exchange_1c_sessions (
    token_hash TEXT PRIMARY KEY,
    user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    sessid     TEXT NOT NULL,
    archive    TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    expires_at TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE exchange_1c_state (
    id    INTEGER PRIMARY KEY CHECK (id = 1),
    state TEXT NOT NULL
);
"#;

/// An exchange session: the 1C user and the source token.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Session {
    pub user_id: i64,
    pub sessid: String,
    /// A received archive that has not been unpacked yet.
    pub archive: Option<String>,
}

/// Opens a session for `hours` hours; expired sessions are deleted.
pub async fn open(
    db: &Db,
    token_hash: &str,
    user: i64,
    sessid: &str,
    hours: u32,
) -> Result<(), DbError> {
    sqlx::query("DELETE FROM exchange_1c_sessions WHERE expires_at < datetime('now')")
        .execute(db.write())
        .await?;
    sqlx::query(
        "INSERT INTO exchange_1c_sessions (token_hash, user_id, sessid, expires_at)
         VALUES (?1, ?2, ?3, datetime('now', ?4))",
    )
    .bind(token_hash)
    .bind(user)
    .bind(sessid)
    .bind(format!("+{hours} hours"))
    .execute(db.write())
    .await?;
    Ok(())
}

/// A valid session of an active, non-blocked user.
pub async fn session(db: &Db, token_hash: &str) -> Result<Option<Session>, DbError> {
    Ok(sqlx::query_as::<_, Session>(
        "SELECT s.user_id, s.sessid, s.archive FROM exchange_1c_sessions s
         JOIN users u ON u.id = s.user_id
         WHERE s.token_hash = ?1 AND s.expires_at >= datetime('now')
           AND u.active = 1 AND u.blocked = 0",
    )
    .bind(token_hash)
    .fetch_optional(db.read())
    .await?)
}

pub async fn set_archive(db: &Db, token_hash: &str, archive: Option<&str>) -> Result<(), DbError> {
    sqlx::query("UPDATE exchange_1c_sessions SET archive = ?2 WHERE token_hash = ?1")
        .bind(token_hash)
        .bind(archive)
        .execute(db.write())
        .await?;
    Ok(())
}

/// CommerceML converter state (JSON), shared by all sessions.
pub async fn load_state(db: &Db) -> Result<Option<String>, DbError> {
    Ok(
        sqlx::query_scalar("SELECT state FROM exchange_1c_state WHERE id = 1")
            .fetch_optional(db.read())
            .await?,
    )
}

pub async fn save_state(db: &Db, state: &str) -> Result<(), DbError> {
    sqlx::query(
        "INSERT INTO exchange_1c_state (id, state) VALUES (1, ?1)
         ON CONFLICT(id) DO UPDATE SET state = excluded.state",
    )
    .bind(state)
    .execute(db.write())
    .await?;
    Ok(())
}

/// Database time on the same scale as `elements.updated_at`.
pub async fn now(db: &Db) -> Result<String, DbError> {
    Ok(sqlx::query_scalar("SELECT datetime('now', ?1)")
        .bind(db.now_modifier())
        .fetch_one(db.read())
        .await?)
}

/// 1C Unix time on the `elements.updated_at` scale.
pub async fn unix_to_db(db: &Db, timestamp: i64) -> Result<String, DbError> {
    Ok(sqlx::query_scalar("SELECT datetime(?1, 'unixepoch', ?2)")
        .bind(timestamp)
        .bind(db.now_modifier())
        .fetch_one(db.read())
        .await?)
}

/// Deactivates active elements of the infoblocks `iblocks` not updated
/// since `since`, and their offers. Returns the number deactivated.
pub async fn deactivate_elements(db: &Db, iblocks: &[String], since: &str) -> Result<u64, DbError> {
    let mut total = 0;
    let mut tx = db.write().begin().await?;
    for code in iblocks {
        let done = sqlx::query(
            "UPDATE elements SET active = 0
             WHERE active = 1 AND (updated_at IS NULL OR updated_at < ?2)
               AND iblock_id = (SELECT id FROM iblocks WHERE code = ?1)",
        )
        .bind(code)
        .bind(since)
        .execute(&mut *tx)
        .await?;
        total += done.rows_affected();
    }
    // An inactive product makes its offers inactive too.
    sqlx::query(
        "UPDATE elements SET active = 0 WHERE active = 1 AND id IN (
             SELECT p.element_id FROM catalog_products p JOIN elements e ON e.id = p.parent_id
             WHERE e.active = 0)",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(total)
}

/// Deactivates sections of the infoblock `iblock` that are not in `keep` (by `xml_id`).
/// Sections without `xml_id` were created on the site, not in 1C, so they are left alone.
pub async fn deactivate_sections(db: &Db, iblock: &str, keep: &[String]) -> Result<u64, DbError> {
    let keep = serde_json::to_string(keep)?;
    let done = sqlx::query(
        "UPDATE sections SET active = 0
         WHERE active = 1 AND xml_id IS NOT NULL
           AND iblock_id = (SELECT id FROM iblocks WHERE code = ?1)
           AND xml_id NOT IN (SELECT value FROM json_each(?2))",
    )
    .bind(iblock)
    .bind(keep)
    .execute(db.write())
    .await?;
    Ok(done.rows_affected())
}

/// Deactivates sections from 1C (with `xml_id`) in the infoblocks `iblocks` that
/// were not updated since `since`. Sections created on the site are left alone.
pub async fn deactivate_stale_sections(
    db: &Db,
    iblocks: &[String],
    since: &str,
) -> Result<u64, DbError> {
    let codes = serde_json::to_string(iblocks)?;
    let done = sqlx::query(
        "UPDATE sections SET active = 0
         WHERE active = 1 AND xml_id IS NOT NULL
           AND (updated_at IS NULL OR updated_at < ?2)
           AND iblock_id IN (SELECT id FROM iblocks
                             WHERE code IN (SELECT value FROM json_each(?1)))",
    )
    .bind(codes)
    .bind(since)
    .execute(db.write())
    .await?;
    Ok(done.rows_affected())
}

/// Product files from the exchange: the first image, the other images and files
/// (media library addresses).
#[derive(Debug, Clone, Default)]
pub struct ProductFiles {
    pub iblock: String,
    pub xml_id: String,
    pub picture: Option<i64>,
    pub more_photo: Vec<String>,
    pub files: Vec<String>,
}

/// Attaches files to products in one transaction: preview and detail images,
/// the `MORE_PHOTO` and `FILES` properties.
pub async fn attach_files(db: &Db, batch: &[ProductFiles]) -> Result<(), DbError> {
    let mut tx = db.write().begin().await?;
    for u in batch {
        sqlx::query(
            "UPDATE elements SET preview_picture = COALESCE(?1, preview_picture),
                    detail_picture = COALESCE(?1, detail_picture),
                    props = json_set(props, '$.MORE_PHOTO', json(?2), '$.FILES', json(?3))
             WHERE iblock_id = (SELECT id FROM iblocks WHERE code = ?4) AND xml_id = ?5",
        )
        .bind(u.picture)
        .bind(serde_json::to_string(&u.more_photo)?)
        .bind(serde_json::to_string(&u.files)?)
        .bind(&u.iblock)
        .bind(&u.xml_id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}
