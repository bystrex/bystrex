//! Reference book records (the counterpart of Highload blocks). A reference book is described in
//! `schema/<code>.toml` (`[reference]`), and records are `reference_items` rows:
//! external code, name, sort and field values in JSON, like an element's
//! `props`. An infoblock property with `type = "reference"` stores the external code.

use serde::Serialize;
use serde_json::{Map, Value};
use sqlx::FromRow;

use crate::error::DbError;
use crate::pool::Db;

/// Core migration.
pub(crate) const SCHEMA: &str = "
CREATE TABLE reference_items (
    id         INTEGER PRIMARY KEY,
    reference  TEXT NOT NULL,
    xml_id     TEXT NOT NULL,
    name       TEXT NOT NULL,
    sort       INTEGER NOT NULL DEFAULT 100,
    props      TEXT NOT NULL DEFAULT '{}',
    legacy_id  INTEGER,
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE UNIQUE INDEX reference_items_xml ON reference_items(reference, xml_id);
CREATE INDEX reference_items_list ON reference_items(reference, sort, id);
";

/// Record limit per query.
pub const MAX_LIST: i64 = 1000;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReferenceItem {
    pub id: i64,
    pub reference: String,
    pub xml_id: String,
    pub name: String,
    pub sort: i64,
    pub props: Map<String, Value>,
    /// Record ID in the previous system.
    pub legacy_id: Option<i64>,
}

#[derive(FromRow)]
struct Row {
    id: i64,
    reference: String,
    xml_id: String,
    name: String,
    sort: i64,
    props: String,
    legacy_id: Option<i64>,
}

impl From<Row> for ReferenceItem {
    fn from(r: Row) -> Self {
        let props = match serde_json::from_str(&r.props) {
            Ok(Value::Object(map)) => map,
            _ => Map::new(),
        };
        Self {
            id: r.id,
            reference: r.reference,
            xml_id: r.xml_id,
            name: r.name,
            sort: r.sort,
            props,
            legacy_id: r.legacy_id,
        }
    }
}

const SELECT: &str =
    "SELECT id, reference, xml_id, name, sort, props, legacy_id FROM reference_items";

/// Reference book records by sort: at most `limit` (up to [`MAX_LIST`]) from `offset`.
pub async fn list(
    db: &Db,
    reference: &str,
    limit: i64,
    offset: i64,
) -> Result<Vec<ReferenceItem>, DbError> {
    let sql = format!("{SELECT} WHERE reference = ?1 ORDER BY sort, id LIMIT ?2 OFFSET ?3");
    let rows = sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(sql))
        .bind(reference)
        .bind(limit.clamp(0, MAX_LIST))
        .bind(offset.max(0))
        .fetch_all(db.read())
        .await?;
    Ok(rows.into_iter().map(ReferenceItem::from).collect())
}

/// Number of records in a reference book.
pub async fn count(db: &Db, reference: &str) -> Result<i64, DbError> {
    Ok(
        sqlx::query_scalar("SELECT COUNT(*) FROM reference_items WHERE reference = ?1")
            .bind(reference)
            .fetch_one(db.read())
            .await?,
    )
}

/// A record by external code.
pub async fn by_xml_id(
    db: &Db,
    reference: &str,
    xml_id: &str,
) -> Result<Option<ReferenceItem>, DbError> {
    let sql = format!("{SELECT} WHERE reference = ?1 AND xml_id = ?2");
    let row = sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(sql))
        .bind(reference)
        .bind(xml_id)
        .fetch_optional(db.read())
        .await?;
    Ok(row.map(ReferenceItem::from))
}

/// Records by external codes, in batches of 500.
pub async fn by_xml_ids(
    db: &Db,
    reference: &str,
    xml_ids: &[String],
) -> Result<Vec<ReferenceItem>, DbError> {
    let mut out = Vec::new();
    for chunk in xml_ids.chunks(500) {
        let marks = vec!["?"; chunk.len()].join(", ");
        let sql = format!("{SELECT} WHERE reference = ? AND xml_id IN ({marks})");
        let mut query = sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(sql)).bind(reference);
        for xml_id in chunk {
            query = query.bind(xml_id);
        }
        out.extend(
            query
                .fetch_all(db.read())
                .await?
                .into_iter()
                .map(ReferenceItem::from),
        );
    }
    Ok(out)
}

/// A record by ID.
pub async fn get(db: &Db, id: i64) -> Result<Option<ReferenceItem>, DbError> {
    let sql = format!("{SELECT} WHERE id = ?1");
    let row = sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_optional(db.read())
        .await?;
    Ok(row.map(ReferenceItem::from))
}

/// Record fields for saving from the admin.
#[derive(Debug, Clone, Default)]
pub struct ItemInput {
    pub xml_id: String,
    pub name: String,
    pub sort: i64,
    pub props: Map<String, Value>,
}

/// Creates (`id = None`) or changes a record; `Ok(Err)` means the external code is taken.
pub async fn save(
    db: &Db,
    reference: &str,
    id: Option<i64>,
    input: &ItemInput,
) -> Result<Result<i64, String>, DbError> {
    let props = serde_json::to_string(&input.props)?;
    let taken: Option<i64> =
        sqlx::query_scalar("SELECT id FROM reference_items WHERE reference = ?1 AND xml_id = ?2")
            .bind(reference)
            .bind(&input.xml_id)
            .fetch_optional(db.read())
            .await?;
    if taken.is_some() && taken != id {
        return Ok(Err(format!(
            "external code {} is already taken",
            input.xml_id
        )));
    }
    let saved: Option<i64> = match id {
        Some(id) => {
            sqlx::query_scalar(
                "UPDATE reference_items SET xml_id = ?1, name = ?2, sort = ?3, props = ?4, \
             updated_at = datetime('now') WHERE id = ?5 AND reference = ?6 RETURNING id",
            )
            .bind(&input.xml_id)
            .bind(&input.name)
            .bind(input.sort)
            .bind(&props)
            .bind(id)
            .bind(reference)
            .fetch_optional(db.write())
            .await?
        }
        None => Some(
            sqlx::query_scalar(
                "INSERT INTO reference_items (reference, xml_id, name, sort, props) \
                 VALUES (?1, ?2, ?3, ?4, ?5) RETURNING id",
            )
            .bind(reference)
            .bind(&input.xml_id)
            .bind(&input.name)
            .bind(input.sort)
            .bind(&props)
            .fetch_one(db.write())
            .await?,
        ),
    };
    Ok(saved.ok_or_else(|| "record not found".to_owned()))
}

/// Deletes a reference book record; `false` means there is no such record.
pub async fn delete(db: &Db, reference: &str, id: i64) -> Result<bool, DbError> {
    let done = sqlx::query("DELETE FROM reference_items WHERE id = ?1 AND reference = ?2")
        .bind(id)
        .bind(reference)
        .execute(db.write())
        .await?;
    Ok(done.rows_affected() > 0)
}
