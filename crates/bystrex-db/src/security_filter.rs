//! Proactive filter settings: whether it is on, the reaction to an attack, the block list
//! and masks of pages where the filter does not work.

use crate::error::DbError;
use crate::pool::Db;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterSettings {
    pub active: bool,
    /// `filter` neutralizes, `clear` clears, `none` leaves as is.
    pub action: String,
    /// Add the attacker's address to the block list.
    pub stop: bool,
    /// For how many minutes.
    pub duration: u32,
    /// Write the attempt to the intrusion log.
    pub log: bool,
    /// Page address masks: `/bitrix/*`, `*/news/*`.
    pub masks: Vec<String>,
}

pub const ACTIONS: [&str; 3] = ["filter", "clear", "none"];

pub async fn get(db: &Db) -> Result<FilterSettings, DbError> {
    let row: Option<(bool, String, bool, i64, bool)> = sqlx::query_as(
        "SELECT active, action, stop, duration, log FROM security_filter WHERE id = 1",
    )
    .fetch_optional(db.read())
    .await?;
    let (active, action, stop, duration, log) =
        row.unwrap_or((true, "filter".into(), false, 30, true));
    let masks = sqlx::query_scalar("SELECT mask FROM security_filter_masks ORDER BY id")
        .fetch_all(db.read())
        .await?;
    Ok(FilterSettings {
        active,
        action,
        stop,
        duration: u32::try_from(duration).unwrap_or(30),
        log,
        masks,
    })
}

pub async fn save(db: &Db, settings: &FilterSettings) -> Result<(), DbError> {
    if !ACTIONS.contains(&settings.action.as_str()) {
        return Err(DbError::InvalidArgument(format!(
            "reaction \"{}\": expected filter, clear or none",
            settings.action
        )));
    }
    if settings.duration == 0 || settings.duration > 525_600 {
        return Err(DbError::InvalidArgument(
            "the stop list term is from 1 minute to a year (525,600 minutes)".into(),
        ));
    }
    let mut tx = db.write().begin().await?;
    sqlx::query(
        "INSERT INTO security_filter (id, active, action, stop, duration, log)
         VALUES (1, ?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(id) DO UPDATE SET active = ?1, action = ?2, stop = ?3, duration = ?4, log = ?5",
    )
    .bind(settings.active)
    .bind(&settings.action)
    .bind(settings.stop)
    .bind(i64::from(settings.duration))
    .bind(settings.log)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM security_filter_masks")
        .execute(&mut *tx)
        .await?;
    for mask in settings
        .masks
        .iter()
        .map(|m| m.trim())
        .filter(|m| !m.is_empty())
    {
        sqlx::query("INSERT INTO security_filter_masks (mask) VALUES (?1)")
            .bind(mask)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}
