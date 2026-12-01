//! Personal admin screen settings per "user + screen" pair: columns,
//! sorting and list page size. The value is JSON whose shape the screen
//! checks; the database stores it as is, but no more than [`MAX_VALUE`] bytes.

use serde_json::Value;

use crate::error::DbError;
use crate::pool::Db;

/// A longer value is not saved.
pub const MAX_VALUE: usize = 4096;
/// A longer screen name is not saved.
pub const MAX_SCREEN: usize = 200;

fn check(screen: &str) -> Result<(), DbError> {
    if screen.is_empty() || screen.len() > MAX_SCREEN {
        return Err(DbError::InvalidArgument("settings screen name".into()));
    }
    Ok(())
}

/// The user's settings for a screen; `None` if missing or corrupted.
pub async fn get(db: &Db, user: i64, screen: &str) -> Result<Option<Value>, DbError> {
    let text: Option<String> =
        sqlx::query_scalar("SELECT value FROM user_options WHERE user_id = ?1 AND screen = ?2")
            .bind(user)
            .bind(screen)
            .fetch_optional(db.read())
            .await?;
    Ok(text.and_then(|t| serde_json::from_str(&t).ok()))
}

/// Saves settings, replacing the previous ones.
pub async fn set(db: &Db, user: i64, screen: &str, value: &Value) -> Result<(), DbError> {
    check(screen)?;
    let text = value.to_string();
    if text.len() > MAX_VALUE {
        return Err(DbError::InvalidArgument(
            "the screen settings are too large".into(),
        ));
    }
    sqlx::query(
        "INSERT INTO user_options (user_id, screen, value) VALUES (?1, ?2, ?3)
         ON CONFLICT (user_id, screen) DO UPDATE SET value = excluded.value",
    )
    .bind(user)
    .bind(screen)
    .bind(text)
    .execute(db.write())
    .await?;
    Ok(())
}

/// Deletes settings: the screen returns to its default view.
pub async fn delete(db: &Db, user: i64, screen: &str) -> Result<(), DbError> {
    sqlx::query("DELETE FROM user_options WHERE user_id = ?1 AND screen = ?2")
        .bind(user)
        .bind(screen)
        .execute(db.write())
        .await?;
    Ok(())
}
