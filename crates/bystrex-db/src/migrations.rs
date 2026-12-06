//! Core migrations. Embedded in the binary and applied when the database is opened.

use crate::error::DbError;
use crate::pool::Db;

mod sql;

const MIGRATIONS: &[(i64, &str)] = &[
    (1, sql::V1),
    (2, sql::V2),
    (3, sql::V3),
    (4, sql::V4),
    (5, sql::V5),
    (6, sql::V6),
    (7, sql::V7),
    (8, sql::V8),
    (9, sql::V9),
    (10, sql::V10),
    (11, crate::socserv::SCHEMA),
    (12, sql::V12),
    (13, sql::V13),
    (14, sql::V14),
    (15, sql::V15),
    (16, sql::V16),
    (17, sql::V17),
    (18, sql::V18),
    (19, crate::import::mail::SCHEMA),
    (20, crate::import::group::SCHEMA),
    (21, crate::references::SCHEMA),
    (22, sql::V22),
    (23, crate::webhooks::SCHEMA),
];

/// Schema version this build knows.
pub(crate) fn latest() -> i64 {
    MIGRATIONS.iter().map(|(v, _)| *v).max().unwrap_or(0)
}

pub(crate) async fn apply(db: &Db) -> Result<(), DbError> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version    INTEGER PRIMARY KEY,
            applied_at TEXT NOT NULL DEFAULT (datetime('now'))
        )",
    )
    .execute(db.write())
    .await?;
    let current: i64 =
        sqlx::query_scalar("SELECT COALESCE(MAX(version), 0) FROM schema_migrations")
            .fetch_one(db.write())
            .await?;
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
        let mut tx = db.write().begin().await?;
        sqlx::raw_sql(*sql).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO schema_migrations (version) VALUES (?1)")
            .bind(version)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        tracing::info!(version, "core migration applied");
    }
    Ok(())
}

/// Migrations of a pluggable module: their own version tracking; tables appear
/// only when the module is enabled.
pub(crate) async fn apply_module(
    db: &Db,
    module: &str,
    list: &[(i64, &'static str)],
) -> Result<(), DbError> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS module_migrations (
            module     TEXT NOT NULL,
            version    INTEGER NOT NULL,
            applied_at TEXT NOT NULL DEFAULT (datetime('now')),
            PRIMARY KEY (module, version)
        )",
    )
    .execute(db.write())
    .await?;
    let current: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(version), 0) FROM module_migrations WHERE module = ?1",
    )
    .bind(module)
    .fetch_one(db.write())
    .await?;
    for (version, sql) in list.iter().filter(|(v, _)| *v > current) {
        let mut tx = db.write().begin().await?;
        sqlx::raw_sql(*sql).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO module_migrations (module, version) VALUES (?1, ?2)")
            .bind(module)
            .bind(version)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        tracing::info!(module, version, "module migration applied");
    }
    Ok(())
}
