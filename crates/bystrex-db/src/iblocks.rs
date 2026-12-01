//! Infoblocks in the database. The source of truth is the `schema/*.toml` files; the database keeps
//! the applied schema snapshot so `bystrex check` can see a divergence.

use bystrex_core::schema::IblockSchema;
use bystrex_core::sites::SiteDirs;
use sqlx::{FromRow, SqliteConnection};

use crate::error::DbError;
use crate::pool::Db;
use crate::schema_plan::{self, Mode};
use crate::urls;

#[derive(Debug, Clone, FromRow)]
pub struct IblockRow {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub kind: String,
    pub schema_json: String,
    pub urls_key: String,
}

pub async fn by_code(db: &Db, code: &str) -> Result<Option<IblockRow>, DbError> {
    Ok(sqlx::query_as::<_, IblockRow>(
        "SELECT id, code, name, kind, schema_json, urls_key FROM iblocks WHERE code = ?1",
    )
    .bind(code)
    .fetch_optional(db.read())
    .await?)
}

/// Element and section counts of each infoblock: `(id, elements, sections)`.
pub async fn counts(db: &Db) -> Result<Vec<(i64, i64, i64)>, DbError> {
    Ok(sqlx::query_as(
        "SELECT i.id, \
           (SELECT COUNT(*) FROM elements e WHERE e.iblock_id = i.id), \
           (SELECT COUNT(*) FROM sections s WHERE s.iblock_id = i.id) \
         FROM iblocks i",
    )
    .fetch_all(db.read())
    .await?)
}

pub async fn list(db: &Db) -> Result<Vec<IblockRow>, DbError> {
    Ok(sqlx::query_as::<_, IblockRow>(
        "SELECT id, code, name, kind, schema_json, urls_key FROM iblocks ORDER BY code",
    )
    .fetch_all(db.read())
    .await?)
}

/// Masks addresses depend on: if the key changed, addresses are recomputed.
fn urls_key(schema: &IblockSchema, sites: &SiteDirs) -> String {
    let h = &schema.header;
    let sites = sites.of(h);
    // Version of the building rules: when they change, addresses are recomputed.
    format!(
        "2|{sites}|{}|{}|{}|{}|{}",
        h.code,
        h.type_id.as_deref().unwrap_or(""),
        h.xml_id.as_deref().unwrap_or(""),
        h.url_section.as_deref().unwrap_or(""),
        h.url_element.as_deref().unwrap_or("")
    )
}

/// Brings the infoblocks table in line with the schema from files (additively: extra
/// infoblocks in the database are not deleted, property values that would be lost are not touched)
/// and recomputes addresses where masks changed.
/// `force` lists infoblock codes whose addresses are recomputed in any case.
pub async fn sync(
    db: &Db,
    schemas: &[IblockSchema],
    sites: &SiteDirs,
    force: &[String],
) -> Result<(), DbError> {
    sync_with(db, schemas, sites, force, Mode::Additive).await
}

pub(crate) async fn sync_with(
    db: &Db,
    schemas: &[IblockSchema],
    sites: &SiteDirs,
    force: &[String],
    mode: Mode,
) -> Result<(), DbError> {
    for schema in schemas {
        let kind = serde_json::to_value(schema.header.kind)?;
        let before = by_code(db, schema.code()).await?;
        // The database holds the applied description: unconfirmed destructive changes are not included.
        let schema_json = match &before {
            Some(row) => {
                let migration = schema_plan::migrate(db, row, schema, mode).await?;
                let mut applied = schema.clone();
                applied.properties = migration.properties;
                serde_json::to_string(&applied)?
            }
            None => serde_json::to_string(schema)?,
        };
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO iblocks (code, name, kind, schema_json) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(code) DO UPDATE SET
                name = excluded.name, kind = excluded.kind, schema_json = excluded.schema_json
             RETURNING id",
        )
        .bind(schema.code())
        .bind(&schema.header.name)
        .bind(kind.as_str().unwrap_or("content"))
        .bind(&schema_json)
        .fetch_one(db.write())
        .await?;
        let mut conn = db.write().acquire().await?;
        let id = keep_legacy_id(&mut conn, id, schema.header.id)
            .await?
            .map_err(|why| DbError::Conflict(format!("infoblock {}: {why}", schema.code())))?;
        drop(conn);
        let key = urls_key(schema, sites);
        let changed = before.is_none_or(|row| row.urls_key != key);
        if changed || force.iter().any(|c| c == schema.code()) {
            urls::rebuild(db, id, schema, sites).await?;
            sqlx::query("UPDATE iblocks SET urls_key = ?1 WHERE id = ?2")
                .bind(&key)
                .bind(id)
                .execute(db.write())
                .await?;
        }
    }
    Ok(())
}

/// Gives an infoblock its previous ID `want`. An empty infoblock always gets it;
/// an infoblock with sections or elements keeps its own, and that is an error, `Err(reason)`.
pub(crate) async fn keep_legacy_id(
    conn: &mut SqliteConnection,
    current: i64,
    want: Option<i64>,
) -> Result<Result<i64, String>, DbError> {
    let Some(want) = want.filter(|w| *w != current) else {
        return Ok(Ok(current));
    };
    let taken: Option<String> = sqlx::query_scalar("SELECT code FROM iblocks WHERE id = ?1")
        .bind(want)
        .fetch_optional(&mut *conn)
        .await?;
    if let Some(other) = taken {
        return Ok(Err(format!(
            "ID {want} already belongs to infoblock {other}"
        )));
    }
    let used: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sections WHERE iblock_id = ?1)
             OR EXISTS(SELECT 1 FROM elements WHERE iblock_id = ?1)",
    )
    .bind(current)
    .fetch_one(&mut *conn)
    .await?;
    if used {
        return Ok(Err(format!(
            "it is already filled in the database under ID {current}, the old ID {want} cannot be applied"
        )));
    }
    sqlx::query("UPDATE iblocks SET id = ?1 WHERE id = ?2")
        .bind(want)
        .bind(current)
        .execute(&mut *conn)
        .await?;
    Ok(Ok(want))
}
