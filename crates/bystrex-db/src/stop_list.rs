//! Proactive protection block list: addresses and subnets denied access to the site and the admin.
//! The `active_to` time is in the site time zone, as in the event log.

use bystrex_core::security::IpNet;
use serde::Serialize;
use sqlx::{FromRow, Sqlite};

use crate::error::DbError;
use crate::pool::Db;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct Rule {
    pub id: i64,
    /// An address or subnet: `203.0.113.7`, `203.0.113.0/24`.
    pub net: String,
    pub active: bool,
    /// Valid until (`YYYY-MM-DD HH:MM:SS`); empty means indefinitely.
    pub active_to: Option<String>,
    pub note: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleInput {
    pub net: String,
    pub active: bool,
    pub active_to: Option<String>,
    pub note: String,
}

const COLUMNS: &str = "id, net, active, active_to, note, created_at";

pub async fn list(db: &Db) -> Result<Vec<Rule>, DbError> {
    Ok(sqlx::query_as::<Sqlite, Rule>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM security_stop_list ORDER BY id DESC"
    )))
    .fetch_all(db.read())
    .await?)
}

pub async fn get(db: &Db, id: i64) -> Result<Option<Rule>, DbError> {
    Ok(sqlx::query_as::<Sqlite, Rule>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM security_stop_list WHERE id = ?1"
    )))
    .bind(id)
    .fetch_optional(db.read())
    .await?)
}

/// Rules in effect: active and not expired.
pub async fn active(db: &Db) -> Result<Vec<IpNet>, DbError> {
    let nets: Vec<String> = sqlx::query_scalar(
        "SELECT net FROM security_stop_list
          WHERE active = 1 AND (active_to IS NULL OR active_to > datetime('now', ?1))",
    )
    .bind(db.now_modifier())
    .fetch_all(db.read())
    .await?;
    Ok(nets.iter().filter_map(|n| IpNet::parse(n)).collect())
}

fn check_time(text: &str) -> bool {
    let b = text.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    b.len() == 19
        && digits(0..4)
        && b[4] == b'-'
        && digits(5..7)
        && b[7] == b'-'
        && digits(8..10)
        && b[10] == b' '
        && digits(11..13)
        && b[13] == b':'
        && digits(14..16)
        && b[16] == b':'
        && digits(17..19)
}

/// Adds (`id = None`) or changes a rule. The address is normalized to `IpNet`.
pub async fn save(db: &Db, id: Option<i64>, input: &RuleInput) -> Result<i64, DbError> {
    let net = IpNet::parse(&input.net).ok_or_else(|| {
        DbError::InvalidArgument(format!(
            "\"{}\" is neither an address nor a subnet; example: 203.0.113.7 or 203.0.113.0/24",
            input.net
        ))
    })?;
    if let Some(to) = input.active_to.as_deref().filter(|t| !check_time(t)) {
        return Err(DbError::InvalidArgument(format!(
            "term \"{to}\": expected YYYY-MM-DD HH:MM:SS"
        )));
    }
    let id = match id {
        Some(id) => {
            sqlx::query(
                "UPDATE security_stop_list SET net = ?2, active = ?3, active_to = ?4, note = ?5
                  WHERE id = ?1",
            )
            .bind(id)
            .bind(net.to_string())
            .bind(input.active)
            .bind(&input.active_to)
            .bind(&input.note)
            .execute(db.write())
            .await?;
            id
        }
        None => {
            sqlx::query_scalar(
                "INSERT INTO security_stop_list (net, active, active_to, note)
                 VALUES (?1, ?2, ?3, ?4) RETURNING id",
            )
            .bind(net.to_string())
            .bind(input.active)
            .bind(&input.active_to)
            .bind(&input.note)
            .fetch_one(db.write())
            .await?
        }
    };
    Ok(id)
}

pub async fn delete(db: &Db, id: i64) -> Result<bool, DbError> {
    let done = sqlx::query("DELETE FROM security_stop_list WHERE id = ?1")
        .bind(id)
        .execute(db.write())
        .await?;
    Ok(done.rows_affected() > 0)
}

/// Blocks an address for `minutes` minutes: this is how the proactive filter responds to an attack.
pub async fn block(db: &Db, ip: &str, minutes: u32, note: &str) -> Result<i64, DbError> {
    let net = IpNet::parse(ip)
        .ok_or_else(|| DbError::InvalidArgument(format!("\"{ip}\" is not an address")))?;
    Ok(sqlx::query_scalar(
        "INSERT INTO security_stop_list (net, active, active_to, note)
         VALUES (?1, 1, datetime('now', ?2, ?3), ?4) RETURNING id",
    )
    .bind(net.to_string())
    .bind(db.now_modifier())
    .bind(format!("+{minutes} minutes"))
    .bind(note)
    .fetch_one(db.write())
    .await?)
}
