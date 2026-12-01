//! Admin login sessions. The database holds only the token hash, so a database leak does not let anyone log in.

use crate::error::DbError;
use crate::pool::Db;

/// A valid session.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Session {
    pub user_id: i64,
    /// Form token (protection against request forgery).
    pub csrf: String,
}

/// Creates a session for `days` days.
pub async fn create(
    db: &Db,
    token_hash: &str,
    user: i64,
    csrf: &str,
    days: u32,
) -> Result<(), DbError> {
    sqlx::query(
        "INSERT INTO sessions (token_hash, user_id, csrf, expires_at)
         VALUES (?1, ?2, ?3, datetime('now', ?4))",
    )
    .bind(token_hash)
    .bind(user)
    .bind(csrf)
    .bind(format!("+{days} days"))
    .execute(db.write())
    .await?;
    // Expired ones are cleaned up along the way.
    sqlx::query("DELETE FROM sessions WHERE expires_at < datetime('now')")
        .execute(db.write())
        .await?;
    Ok(())
}

/// The session was opened no more than `minutes` minutes ago. Actions that give
/// permanent access to the account require a fresh login: a session opened long ago
/// may have fallen into the wrong hands.
pub async fn is_fresh(db: &Db, token_hash: &str, minutes: u32) -> Result<bool, DbError> {
    let n: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sessions WHERE token_hash = ?1 AND created_at >= datetime('now', ?2)",
    )
    .bind(token_hash)
    .bind(format!("-{minutes} minutes"))
    .fetch_one(db.read())
    .await?;
    Ok(n > 0)
}

/// A session by token hash, if it has not expired and the user is active.
pub async fn get(db: &Db, token_hash: &str) -> Result<Option<Session>, DbError> {
    Ok(sqlx::query_as::<_, Session>(
        "SELECT s.user_id, s.csrf FROM sessions s JOIN users u ON u.id = s.user_id
         WHERE s.token_hash = ?1 AND s.expires_at >= datetime('now')
           AND u.active = 1 AND u.blocked = 0",
    )
    .bind(token_hash)
    .fetch_optional(db.read())
    .await?)
}

pub async fn delete(db: &Db, token_hash: &str) -> Result<(), DbError> {
    sqlx::query("DELETE FROM sessions WHERE token_hash = ?1")
        .bind(token_hash)
        .execute(db.write())
        .await?;
    Ok(())
}

/// Ends all of a user's sessions (password change, blocking).
/// Closes the user's other sessions except the one with the hash `keep`.
pub async fn delete_others(db: &Db, user: i64, keep: &str) -> Result<(), DbError> {
    sqlx::query("DELETE FROM sessions WHERE user_id = ?1 AND token_hash <> ?2")
        .bind(user)
        .bind(keep)
        .execute(db.write())
        .await?;
    Ok(())
}

pub async fn delete_for_user(db: &Db, user: i64) -> Result<(), DbError> {
    sqlx::query("DELETE FROM sessions WHERE user_id = ?1")
        .bind(user)
        .execute(db.write())
        .await?;
    Ok(())
}

/// Remembers the browser the user logged in from for `days` days.
pub async fn add_device(db: &Db, token_hash: &str, user: i64, days: u32) -> Result<(), DbError> {
    sqlx::query(
        "INSERT OR REPLACE INTO login_devices (token_hash, user_id, expires_at)
         VALUES (?1, ?2, datetime('now', ?3))",
    )
    .bind(token_hash)
    .bind(user)
    .bind(format!("+{days} days"))
    .execute(db.write())
    .await?;
    sqlx::query("DELETE FROM login_devices WHERE expires_at < datetime('now')")
        .execute(db.write())
        .await?;
    Ok(())
}

/// The user has already logged in from a browser with this token.
pub async fn is_device(db: &Db, token_hash: &str, user: i64) -> Result<bool, DbError> {
    let n: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM login_devices
          WHERE token_hash = ?1 AND user_id = ?2 AND expires_at >= datetime('now')",
    )
    .bind(token_hash)
    .bind(user)
    .fetch_one(db.read())
    .await?;
    Ok(n > 0)
}
