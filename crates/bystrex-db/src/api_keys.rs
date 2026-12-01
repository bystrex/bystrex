//! REST API keys. A key is `bx_` followed by 40 hex characters; the database holds only
//! the key's SHA-256 and its first characters for recognizing it in the list. A request with
//! a key runs with the permissions of its owner's groups.

use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{FromRow, Sqlite};

use crate::error::DbError;
use crate::pool::Db;

/// Prefix of every key.
pub const KEY_PREFIX: &str = "bx_";
/// How many key characters are shown in the list.
const SHOWN: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct ApiKey {
    pub id: i64,
    pub user_id: i64,
    pub login: String,
    pub name: String,
    /// Start of the key: `bx_1a2b3c4`.
    pub prefix: String,
    pub active: bool,
    pub created_at: String,
    pub last_used_at: Option<String>,
}

const SELECT: &str = "SELECT k.id, k.user_id, u.login, k.name, k.prefix, k.active, k.created_at, \
                      k.last_used_at FROM api_keys k JOIN users u ON u.id = k.user_id";

fn hash(key: &str) -> String {
    Sha256::digest(key.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn new_key() -> Result<String, DbError> {
    let mut buf = [0u8; 20];
    getrandom::getrandom(&mut buf).map_err(|e| DbError::InvalidArgument(e.to_string()))?;
    let body: String = buf.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("{KEY_PREFIX}{body}"))
}

/// Issues a key to a user. Returns the id and the key itself, which cannot be retrieved again.
pub async fn issue(db: &Db, user_id: i64, name: &str) -> Result<(i64, String), DbError> {
    let key = new_key()?;
    let prefix: String = key.chars().take(SHOWN).collect();
    let id = sqlx::query_scalar(
        "INSERT INTO api_keys (user_id, name, key_hash, prefix) VALUES (?1, ?2, ?3, ?4) RETURNING id",
    )
    .bind(user_id)
    .bind(name.trim())
    .bind(hash(&key))
    .bind(prefix)
    .fetch_one(db.write())
    .await?;
    Ok((id, key))
}

pub async fn list(db: &Db, user_id: Option<i64>) -> Result<Vec<ApiKey>, DbError> {
    Ok(
        sqlx::query_as::<Sqlite, ApiKey>(sqlx::AssertSqlSafe(format!(
            "{SELECT} WHERE ?1 IS NULL OR k.user_id = ?1 ORDER BY k.id DESC"
        )))
        .bind(user_id)
        .fetch_all(db.read())
        .await?,
    )
}

pub async fn get(db: &Db, id: i64) -> Result<Option<ApiKey>, DbError> {
    Ok(
        sqlx::query_as::<Sqlite, ApiKey>(sqlx::AssertSqlSafe(format!("{SELECT} WHERE k.id = ?1")))
            .bind(id)
            .fetch_optional(db.read())
            .await?,
    )
}

pub async fn set_active(db: &Db, id: i64, active: bool) -> Result<bool, DbError> {
    let done = sqlx::query("UPDATE api_keys SET active = ?2 WHERE id = ?1")
        .bind(id)
        .bind(active)
        .execute(db.write())
        .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn delete(db: &Db, id: i64) -> Result<bool, DbError> {
    let done = sqlx::query("DELETE FROM api_keys WHERE id = ?1")
        .bind(id)
        .execute(db.write())
        .await?;
    Ok(done.rows_affected() > 0)
}

/// Owner of a valid key: the key is active, the user is active and not blocked.
/// The last-used time is updated at most once a minute.
pub async fn authenticate(db: &Db, key: &str) -> Result<Option<i64>, DbError> {
    if !key.starts_with(KEY_PREFIX) {
        return Ok(None);
    }
    let hash = hash(key);
    let found: Option<(i64, i64)> = sqlx::query_as(
        "SELECT k.id, k.user_id FROM api_keys k JOIN users u ON u.id = k.user_id
         WHERE k.key_hash = ?1 AND k.active = 1 AND u.active = 1 AND u.blocked = 0",
    )
    .bind(&hash)
    .fetch_optional(db.read())
    .await?;
    let Some((id, user)) = found else {
        return Ok(None);
    };
    sqlx::query(
        "UPDATE api_keys SET last_used_at = datetime('now', ?2)
         WHERE id = ?1 AND (last_used_at IS NULL OR last_used_at < datetime('now', ?2, '-1 minute'))",
    )
    .bind(id)
    .bind(db.now_modifier())
    .execute(db.write())
    .await?;
    Ok(Some(user))
}
