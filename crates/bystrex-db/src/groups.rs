//! User groups and letter permissions, as in the previous system:
//! the later the letter in the alphabet, the wider the permission; with several groups the
//! highest one wins. "Administrators" always have full access.

use serde::Serialize;
use sqlx::FromRow;

use crate::error::DbError;
use crate::pool::Db;

/// "Administrators".
pub const ADMINS: i64 = 1;
/// "All users", including unauthenticated ones.
pub const EVERYONE: i64 = 2;

/// No access.
pub const DENY: char = 'D';
/// Full access to the module.
pub const FULL_MODULE: char = 'W';
/// Full access to the infoblock (including changing permissions).
pub const FULL_IBLOCK: char = 'X';

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct GroupRow {
    pub id: i64,
    pub code: Option<String>,
    pub name: String,
    pub description: String,
    pub active: bool,
    pub sort: i64,
    pub updated_at: String,
    /// Number of users in the group.
    pub users: i64,
}

#[derive(Debug, Clone, Default)]
pub struct GroupInput {
    pub code: Option<String>,
    pub name: String,
    pub description: String,
    pub active: bool,
    pub sort: i64,
}

const SELECT: &str = "SELECT g.id, g.code, g.name, g.description, g.active, g.sort, g.updated_at,
       (SELECT COUNT(*) FROM user_groups ug WHERE ug.group_id = g.id) AS users
  FROM access_groups g";

pub async fn list(db: &Db) -> Result<Vec<GroupRow>, DbError> {
    let sql = format!("{SELECT} ORDER BY g.sort, g.id");
    Ok(sqlx::query_as::<_, GroupRow>(sqlx::AssertSqlSafe(sql))
        .fetch_all(db.read())
        .await?)
}

pub async fn by_id(db: &Db, id: i64) -> Result<Option<GroupRow>, DbError> {
    let sql = format!("{SELECT} WHERE g.id = ?1");
    Ok(sqlx::query_as::<_, GroupRow>(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_optional(db.read())
        .await?)
}

/// Creates (`id = None`) or updates a group.
pub async fn save(db: &Db, id: Option<i64>, input: &GroupInput) -> Result<i64, DbError> {
    let code = input.code.as_deref().filter(|c| !c.trim().is_empty());
    Ok(sqlx::query_scalar(
        "INSERT INTO access_groups (id, code, name, description, active, sort, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, datetime('now', ?7))
         ON CONFLICT(id) DO UPDATE SET
            code = excluded.code, name = excluded.name, description = excluded.description,
            active = excluded.active, sort = excluded.sort, updated_at = excluded.updated_at
         RETURNING id",
    )
    .bind(id)
    .bind(code)
    .bind(&input.name)
    .bind(&input.description)
    .bind(input.active)
    .bind(input.sort)
    .bind(db.now_modifier())
    .fetch_one(db.write())
    .await?)
}

/// Deletes a group. System groups are not deleted.
pub async fn delete(db: &Db, id: i64) -> Result<bool, DbError> {
    if id == ADMINS || id == EVERYONE {
        return Err(DbError::InvalidArgument(
            "a system group cannot be deleted".into(),
        ));
    }
    let done = sqlx::query("DELETE FROM access_groups WHERE id = ?1")
        .bind(id)
        .execute(db.write())
        .await?;
    Ok(done.rows_affected() > 0)
}

/// The group's module permissions: module → letter.
pub async fn module_rights(db: &Db, group: i64) -> Result<Vec<(String, String)>, DbError> {
    Ok(sqlx::query_as(
        "SELECT module, letter FROM module_rights WHERE group_id = ?1 ORDER BY module",
    )
    .bind(group)
    .fetch_all(db.read())
    .await?)
}

/// Replaces the group's module permissions; an empty letter means "default" (the row is deleted).
pub async fn set_module_rights(
    db: &Db,
    group: i64,
    rights: &[(String, String)],
) -> Result<(), DbError> {
    let mut tx = db.write().begin().await?;
    sqlx::query("DELETE FROM module_rights WHERE group_id = ?1")
        .bind(group)
        .execute(&mut *tx)
        .await?;
    for (module, letter) in rights.iter().filter(|(_, l)| valid_letter(l)) {
        sqlx::query("INSERT INTO module_rights (group_id, module, letter) VALUES (?1, ?2, ?3)")
            .bind(group)
            .bind(module)
            .bind(letter)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Group permissions on an infoblock: group → letter.
pub async fn iblock_rights(db: &Db, iblock: i64) -> Result<Vec<(i64, String)>, DbError> {
    Ok(sqlx::query_as(
        "SELECT group_id, letter FROM iblock_rights WHERE iblock_id = ?1 ORDER BY group_id",
    )
    .bind(iblock)
    .fetch_all(db.read())
    .await?)
}

/// Replaces group permissions on an infoblock.
pub async fn set_iblock_rights(
    db: &Db,
    iblock: i64,
    rights: &[(i64, String)],
) -> Result<(), DbError> {
    let mut tx = db.write().begin().await?;
    sqlx::query("DELETE FROM iblock_rights WHERE iblock_id = ?1")
        .bind(iblock)
        .execute(&mut *tx)
        .await?;
    for (group, letter) in rights.iter().filter(|(_, l)| valid_letter(l)) {
        sqlx::query("INSERT INTO iblock_rights (iblock_id, group_id, letter) VALUES (?1, ?2, ?3)")
            .bind(iblock)
            .bind(group)
            .bind(letter)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

fn valid_letter(letter: &str) -> bool {
    letter.len() == 1 && letter.chars().all(|c| c.is_ascii_uppercase())
}

fn highest(letters: impl IntoIterator<Item = String>) -> char {
    letters
        .into_iter()
        .filter_map(|l| l.chars().next())
        .max()
        .unwrap_or(DENY)
}

fn placeholders(groups: &[i64]) -> String {
    groups
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

/// Permission of a set of groups on a module: the highest letter; "Administrators" get `W`.
pub async fn module_letter(db: &Db, groups: &[i64], module: &str) -> Result<char, DbError> {
    if groups.contains(&ADMINS) {
        return Ok(FULL_MODULE);
    }
    if groups.is_empty() {
        return Ok(DENY);
    }
    let sql = format!(
        "SELECT letter FROM module_rights WHERE module = ?1 AND group_id IN ({})",
        placeholders(groups)
    );
    let letters: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(module)
        .fetch_all(db.read())
        .await?;
    Ok(highest(letters))
}

/// Permission of a set of groups on an infoblock. Full permission on the infoblocks module overrides
/// permissions on an individual infoblock; "Administrators" get `X`.
pub async fn iblock_letter(db: &Db, groups: &[i64], iblock: i64) -> Result<char, DbError> {
    if groups.contains(&ADMINS) || module_letter(db, groups, "iblock").await? >= FULL_MODULE {
        return Ok(FULL_IBLOCK);
    }
    if groups.is_empty() {
        return Ok(DENY);
    }
    let sql = format!(
        "SELECT letter FROM iblock_rights WHERE iblock_id = ?1 AND group_id IN ({})",
        placeholders(groups)
    );
    let letters: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(iblock)
        .fetch_all(db.read())
        .await?;
    Ok(highest(letters))
}
