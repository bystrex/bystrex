//! Users and their groups. The password is stored only as a hash; the caller hashes it.

use serde::Serialize;
use sqlx::FromRow;

use crate::error::DbError;
use crate::pool::Db;

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct UserRow {
    pub id: i64,
    pub login: String,
    pub email: String,
    pub name: String,
    pub last_name: String,
    pub second_name: String,
    pub active: bool,
    pub blocked: bool,
    pub xml_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub last_login: Option<String>,
}

const COLUMNS: &str = "id, login, email, name, last_name, second_name, active, blocked, xml_id, \
                       created_at, updated_at, last_login";

/// User fields set by the form.
#[derive(Debug, Clone, Default)]
pub struct UserInput {
    pub login: String,
    pub email: String,
    pub name: String,
    pub last_name: String,
    pub second_name: String,
    pub active: bool,
    pub blocked: bool,
}

/// Group membership with an optional activity period (`YYYY-MM-DD HH:MM:SS`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct Membership {
    pub group_id: i64,
    pub active_from: Option<String>,
    pub active_to: Option<String>,
}

/// Login credentials.
#[derive(Debug, Clone, FromRow)]
pub struct Credentials {
    pub id: i64,
    pub password_hash: String,
    pub active: bool,
    pub blocked: bool,
}

/// Filter and order of the user list.
#[derive(Debug, Clone, Default)]
pub struct UserQuery {
    /// Substring of the login, email, first or last name.
    pub search: String,
    pub active: Option<bool>,
    pub group: Option<i64>,
    /// Sort column from [`ORDER_COLUMNS`] and direction.
    pub order: (String, bool),
    pub page: u64,
    pub page_size: u64,
}

/// Columns the list can be sorted by.
pub const ORDER_COLUMNS: &[&str] = &[
    "id",
    "login",
    "email",
    "name",
    "last_name",
    "active",
    "updated_at",
    "last_login",
];

pub async fn count(db: &Db) -> Result<i64, DbError> {
    Ok(sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(db.read())
        .await?)
}

pub async fn by_id(db: &Db, id: i64) -> Result<Option<UserRow>, DbError> {
    let sql = format!("SELECT {COLUMNS} FROM users WHERE id = ?1");
    Ok(sqlx::query_as::<_, UserRow>(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_optional(db.read())
        .await?)
}

pub async fn credentials(db: &Db, login: &str) -> Result<Option<Credentials>, DbError> {
    Ok(sqlx::query_as::<_, Credentials>(
        "SELECT id, password_hash, active, blocked FROM users WHERE login = ?1",
    )
    .bind(login)
    .fetch_optional(db.read())
    .await?)
}

/// Records a user login.
pub async fn touch_login(db: &Db, id: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE users SET last_login = datetime('now', ?2) WHERE id = ?1")
        .bind(id)
        .bind(db.now_modifier())
        .execute(db.write())
        .await?;
    Ok(())
}

/// The login is taken by another user (case-insensitive).
pub async fn login_taken(db: &Db, login: &str, own: Option<i64>) -> Result<bool, DbError> {
    let other: Option<i64> =
        sqlx::query_scalar("SELECT id FROM users WHERE login = ?1 AND id <> COALESCE(?2, -1)")
            .bind(login)
            .bind(own)
            .fetch_optional(db.read())
            .await?;
    Ok(other.is_some())
}

/// Creates (`id = None`) or updates a user. A `None` password hash means the password does not change.
pub async fn save(
    db: &Db,
    id: Option<i64>,
    input: &UserInput,
    password_hash: Option<&str>,
) -> Result<i64, DbError> {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO users (id, login, email, name, last_name, second_name, active, blocked,
                            password_hash, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, COALESCE(?9, ''),
                 datetime('now', ?10), datetime('now', ?10))
         ON CONFLICT(id) DO UPDATE SET
            login = excluded.login, email = excluded.email, name = excluded.name,
            last_name = excluded.last_name, second_name = excluded.second_name,
            active = excluded.active, blocked = excluded.blocked,
            password_hash = COALESCE(?9, users.password_hash), updated_at = excluded.updated_at
         RETURNING id",
    )
    .bind(id)
    .bind(&input.login)
    .bind(&input.email)
    .bind(&input.name)
    .bind(&input.last_name)
    .bind(&input.second_name)
    .bind(input.active)
    .bind(input.blocked)
    .bind(password_hash)
    .bind(db.now_modifier())
    .fetch_one(db.write())
    .await?;
    Ok(id)
}

pub async fn delete(db: &Db, id: i64) -> Result<bool, DbError> {
    let done = sqlx::query("DELETE FROM users WHERE id = ?1")
        .bind(id)
        .execute(db.write())
        .await?;
    Ok(done.rows_affected() > 0)
}

/// All of the user's groups with periods.
pub async fn memberships(db: &Db, user: i64) -> Result<Vec<Membership>, DbError> {
    Ok(sqlx::query_as::<_, Membership>(
        "SELECT group_id, active_from, active_to FROM user_groups WHERE user_id = ?1 ORDER BY group_id",
    )
    .bind(user)
    .fetch_all(db.read())
    .await?)
}

/// Groups in effect now: active and within the membership period; "All users" always.
pub async fn active_groups(db: &Db, user: i64) -> Result<Vec<i64>, DbError> {
    let mut groups: Vec<i64> = sqlx::query_scalar(
        "SELECT g.id FROM user_groups ug JOIN access_groups g ON g.id = ug.group_id
         WHERE ug.user_id = ?1 AND g.active = 1
           AND (ug.active_from IS NULL OR ug.active_from <= datetime('now', ?2))
           AND (ug.active_to IS NULL OR ug.active_to >= datetime('now', ?2))",
    )
    .bind(user)
    .bind(db.now_modifier())
    .fetch_all(db.read())
    .await?;
    if !groups.contains(&crate::groups::EVERYONE) {
        groups.push(crate::groups::EVERYONE);
    }
    groups.sort_unstable();
    Ok(groups)
}

/// Replaces the user's groups. "All users" is not stored: everyone is in it.
pub async fn set_memberships(db: &Db, user: i64, list: &[Membership]) -> Result<(), DbError> {
    let mut tx = db.write().begin().await?;
    sqlx::query("DELETE FROM user_groups WHERE user_id = ?1")
        .bind(user)
        .execute(&mut *tx)
        .await?;
    for m in list
        .iter()
        .filter(|m| m.group_id != crate::groups::EVERYONE)
    {
        sqlx::query(
            "INSERT OR REPLACE INTO user_groups (user_id, group_id, active_from, active_to)
             VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(user)
        .bind(m.group_id)
        .bind(&m.active_from)
        .bind(&m.active_to)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// A page of the user list and the total number found.
pub async fn list(db: &Db, q: &UserQuery) -> Result<(Vec<UserRow>, u64), DbError> {
    let column = ORDER_COLUMNS
        .iter()
        .find(|c| **c == q.order.0)
        .copied()
        .unwrap_or("id");
    let direction = if q.order.1 { "DESC" } else { "ASC" };
    let filter = "WHERE (?1 = '' OR instr(lower(login || ' ' || email || ' ' || name || ' ' \
                  || last_name), lower(?1)) > 0)
                  AND (?2 IS NULL OR active = ?2)
                  AND (?3 IS NULL OR id IN (SELECT user_id FROM user_groups WHERE group_id = ?3)
                       OR ?3 = 2)";
    let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) FROM users {filter}"
    )))
    .bind(&q.search)
    .bind(q.active)
    .bind(q.group)
    .fetch_one(db.read())
    .await?;
    let size = q.page_size.clamp(1, 500);
    let offset = q.page.saturating_sub(1).saturating_mul(size);
    let sql = format!(
        "SELECT {COLUMNS} FROM users {filter} ORDER BY {column} {direction}, id LIMIT ?4 OFFSET ?5"
    );
    let rows = sqlx::query_as::<_, UserRow>(sqlx::AssertSqlSafe(sql))
        .bind(&q.search)
        .bind(q.active)
        .bind(q.group)
        .bind(i64::try_from(size).unwrap_or(20))
        .bind(i64::try_from(offset).unwrap_or(0))
        .fetch_all(db.read())
        .await?;
    Ok((rows, u64::try_from(total).unwrap_or(0)))
}
