//! Links of external services to users ("Social services"): a pair
//! (service, user ID in the service) points to a site user.

use serde::Serialize;
use sqlx::FromRow;

use crate::error::DbError;
use crate::pool::Db;

/// Migration: `EXTERNAL_AUTH_ID` on users and the links table.
pub(crate) const SCHEMA: &str = r#"
ALTER TABLE users ADD COLUMN external_auth_id TEXT NOT NULL DEFAULT '';
CREATE TABLE socserv_links (
    id          INTEGER PRIMARY KEY,
    user_id     INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    service     TEXT NOT NULL,
    xml_id      TEXT NOT NULL,
    login       TEXT NOT NULL DEFAULT '',
    name        TEXT NOT NULL DEFAULT '',
    last_name   TEXT NOT NULL DEFAULT '',
    email       TEXT NOT NULL DEFAULT '',
    can_delete  INTEGER NOT NULL DEFAULT 1,
    created_at  TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at  TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE (service, xml_id)
);
CREATE INDEX socserv_links_user ON socserv_links(user_id);
"#;

/// A link.
#[derive(Debug, Clone, PartialEq, Eq, FromRow, Serialize)]
pub struct Link {
    pub id: i64,
    pub user_id: i64,
    pub service: String,
    pub xml_id: String,
    pub login: String,
    pub name: String,
    pub last_name: String,
    pub email: String,
    /// The original link of a user created by logging in through the service cannot be deleted.
    pub can_delete: bool,
    pub created_at: String,
}

/// Link data from the service.
#[derive(Debug, Clone, Default)]
pub struct LinkInput<'a> {
    pub service: &'a str,
    pub xml_id: &'a str,
    pub login: &'a str,
    pub name: &'a str,
    pub last_name: &'a str,
    pub email: &'a str,
}

const COLUMNS: &str =
    "id, user_id, service, xml_id, login, name, last_name, email, can_delete, created_at";

pub async fn find(db: &Db, service: &str, xml_id: &str) -> Result<Option<Link>, DbError> {
    let sql = format!("SELECT {COLUMNS} FROM socserv_links WHERE service = ?1 AND xml_id = ?2");
    Ok(sqlx::query_as::<_, Link>(sqlx::AssertSqlSafe(sql))
        .bind(service)
        .bind(xml_id)
        .fetch_optional(db.read())
        .await?)
}

pub async fn for_user(db: &Db, user: i64) -> Result<Vec<Link>, DbError> {
    let sql = format!("SELECT {COLUMNS} FROM socserv_links WHERE user_id = ?1 ORDER BY id");
    Ok(sqlx::query_as::<_, Link>(sqlx::AssertSqlSafe(sql))
        .bind(user)
        .fetch_all(db.read())
        .await?)
}

/// Links a service to a user.
pub async fn add(
    db: &Db,
    user: i64,
    input: &LinkInput<'_>,
    can_delete: bool,
) -> Result<i64, DbError> {
    Ok(sqlx::query_scalar(
        "INSERT INTO socserv_links (user_id, service, xml_id, login, name, last_name, email,
                                    can_delete, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, datetime('now', ?9), datetime('now', ?9))
         RETURNING id",
    )
    .bind(user)
    .bind(input.service)
    .bind(input.xml_id)
    .bind(input.login)
    .bind(input.name)
    .bind(input.last_name)
    .bind(input.email)
    .bind(can_delete)
    .bind(db.now_modifier())
    .fetch_one(db.write())
    .await?)
}

/// Updates the link's name and email on login.
pub async fn refresh(db: &Db, id: i64, input: &LinkInput<'_>) -> Result<(), DbError> {
    sqlx::query(
        "UPDATE socserv_links SET login = ?2, name = ?3, last_name = ?4, email = ?5,
                updated_at = datetime('now', ?6) WHERE id = ?1",
    )
    .bind(id)
    .bind(input.login)
    .bind(input.name)
    .bind(input.last_name)
    .bind(input.email)
    .bind(db.now_modifier())
    .execute(db.write())
    .await?;
    Ok(())
}

/// Deletes a user's link if it may be deleted.
pub async fn delete(db: &Db, id: i64, user: i64) -> Result<bool, DbError> {
    let done =
        sqlx::query("DELETE FROM socserv_links WHERE id = ?1 AND user_id = ?2 AND can_delete = 1")
            .bind(id)
            .bind(user)
            .execute(db.write())
            .await?;
    Ok(done.rows_affected() > 0)
}

/// An active user with `XML_ID` and `EXTERNAL_AUTH_ID` = the service or `socservices`:
/// this is how users migrated without links are found (`OnFindSocialservicesUser`).
pub async fn find_user(
    db: &Db,
    service: &str,
    external: &str,
    xml_id: &str,
) -> Result<Option<i64>, DbError> {
    Ok(sqlx::query_scalar(
        "SELECT id FROM users WHERE xml_id = ?1 AND external_auth_id IN (?2, ?3)
           AND active = 1 AND blocked = 0 ORDER BY id LIMIT 1",
    )
    .bind(xml_id)
    .bind(service)
    .bind(external)
    .fetch_optional(db.read())
    .await?)
}

/// Sets the user's `EXTERNAL_AUTH_ID` and `XML_ID`.
pub async fn set_external(db: &Db, user: i64, external: &str, xml_id: &str) -> Result<(), DbError> {
    sqlx::query("UPDATE users SET external_auth_id = ?2, xml_id = ?3 WHERE id = ?1")
        .bind(user)
        .bind(external)
        .bind(xml_id)
        .execute(db.write())
        .await?;
    Ok(())
}
