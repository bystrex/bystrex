//! Previous addresses, previous IDs and redirects from import records.

use bystrex_core::migrate::RedirectRecord;
use bystrex_core::urlmask::decode_path;
use sqlx::SqliteConnection;

use crate::error::DbError;
use crate::paths::split_rule;

pub(super) async fn put_legacy(
    conn: &mut SqliteConnection,
    path: Option<&str>,
    kind: &str,
    id: i64,
) -> Result<(), DbError> {
    let Some(path) = path.map(decode_path).filter(|p| !p.is_empty()) else {
        return Ok(());
    };
    sqlx::query(
        "INSERT INTO legacy_paths (site, path, kind, entity_id) VALUES ('', ?1, ?2, ?3)
         ON CONFLICT(site, path) DO UPDATE SET kind = excluded.kind, entity_id = excluded.entity_id",
    )
    .bind(path)
    .bind(kind)
    .bind(id)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The record's previous ID is kept as is. Not possible if the record is already in the database
/// under another ID or if the ID is taken by another record.
pub(super) async fn check_legacy_id(
    conn: &mut SqliteConnection,
    table: &'static str,
    existing: Option<i64>,
    want: Option<i64>,
) -> Result<Result<(), String>, DbError> {
    let Some(want) = want else {
        return Ok(Ok(()));
    };
    if want <= 0 {
        return Ok(Err(format!("ID {want} must be positive")));
    }
    if let Some(have) = existing {
        return Ok(if have == want {
            Ok(())
        } else {
            Err(format!(
                "already in the database under ID {have}, the old ID {want} cannot be applied"
            ))
        });
    }
    let sql = if table == "sections" {
        "SELECT xml_id FROM sections WHERE id = ?1"
    } else {
        "SELECT xml_id FROM elements WHERE id = ?1"
    };
    let taken: Option<Option<String>> = sqlx::query_scalar(sql)
        .bind(want)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(match taken {
        Some(xml_id) => Err(format!(
            "ID {want} is already taken by record {}",
            xml_id.unwrap_or_default()
        )),
        None => Ok(()),
    })
}

pub(super) async fn put_redirect(
    conn: &mut SqliteConnection,
    r: &RedirectRecord,
) -> Result<bool, DbError> {
    let from = decode_path(&r.from);
    let (from, to, is_prefix) = split_rule(&from, &r.to);
    let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM redirects WHERE from_path = ?1")
        .bind(from)
        .fetch_optional(&mut *conn)
        .await?;
    sqlx::query(
        "INSERT INTO redirects (from_path, to_path, code, is_prefix) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(from_path) DO UPDATE SET
            to_path = excluded.to_path, code = excluded.code, is_prefix = excluded.is_prefix",
    )
    .bind(from)
    .bind(to)
    .bind(i64::from(r.code))
    .bind(is_prefix)
    .execute(&mut *conn)
    .await?;
    Ok(existing.is_none())
}
