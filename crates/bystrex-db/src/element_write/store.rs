//! Writing and deleting an element in one transaction with the "after" event.

use bystrex_core::schema::{IblockSchema, PropertySchema};
use bystrex_core::sites::SiteDirs;
use serde_json::{json, Map, Value};
use sqlx::{FromRow, SqliteConnection};

use super::check::load_iblock;
use super::input::{self, get, text};
use super::Prepared;
use crate::error::DbError;
use crate::paths::KIND_ELEMENT;
use crate::pool::Db;
use crate::queue;
use crate::urls::{element_url, UrlSection};

#[derive(Debug, Default, FromRow)]
struct Row {
    section_id: Option<i64>,
    xml_id: Option<String>,
    code: String,
    name: String,
    sort: i64,
    active: bool,
    active_from: Option<String>,
    active_to: Option<String>,
    preview_text: Option<String>,
    detail_text: Option<String>,
    preview_text_type: Option<String>,
    detail_text_type: Option<String>,
    props: String,
    tags: Option<String>,
    seo_title: Option<String>,
    seo_description: Option<String>,
    seo_h1: Option<String>,
    seo_keywords: Option<String>,
}

/// Text type, as in `CIBlockElement`: `html` is markup, anything else is text.
fn text_type(v: &Value) -> String {
    if text(v).trim().eq_ignore_ascii_case("html") {
        "html".into()
    } else {
        "text".into()
    }
}

fn opt_text(v: &Value) -> Option<String> {
    Some(text(v)).filter(|t| !t.is_empty())
}

/// Passed fields on top of the previous values; `PROPERTY_VALUES` replaces properties as a whole.
fn apply(
    row: &mut Row,
    fields: &Map<String, Value>,
    props: &[PropertySchema],
) -> Result<(), DbError> {
    if let Some(v) = fields.get("NAME") {
        row.name = text(v);
    }
    if let Some(v) = fields.get("CODE") {
        row.code = text(v);
    }
    if let Some(v) = get(fields, &["XML_ID", "EXTERNAL_ID"]) {
        row.xml_id = opt_text(v);
    }
    if let Some(v) = fields.get("SORT") {
        row.sort = input::int(v).unwrap_or(500);
    }
    if let Some(v) = fields.get("ACTIVE") {
        row.active = input::flag(v);
    }
    if let Some(v) = get(fields, &["ACTIVE_FROM", "DATE_ACTIVE_FROM"]) {
        row.active_from = input::date(v);
    }
    if let Some(v) = get(fields, &["ACTIVE_TO", "DATE_ACTIVE_TO"]) {
        row.active_to = input::date(v);
    }
    if let Some(v) = fields.get("PREVIEW_TEXT") {
        row.preview_text = opt_text(v);
    }
    if let Some(v) = fields.get("DETAIL_TEXT") {
        row.detail_text = opt_text(v);
    }
    if let Some(v) = fields.get("PREVIEW_TEXT_TYPE") {
        row.preview_text_type = Some(text_type(v));
    }
    if let Some(v) = fields.get("DETAIL_TEXT_TYPE") {
        row.detail_text_type = Some(text_type(v));
    }
    if let Some(v) = fields.get("TAGS") {
        row.tags = bystrex_core::tags::normalize(&text(v));
    }
    // Element SEO: an empty value falls back to the infoblock template.
    if let Some(Value::Object(seo)) = fields.get("IPROPERTY_TEMPLATES") {
        for (key, slot) in [
            ("ELEMENT_META_TITLE", &mut row.seo_title),
            ("ELEMENT_META_DESCRIPTION", &mut row.seo_description),
            ("ELEMENT_PAGE_TITLE", &mut row.seo_h1),
            ("ELEMENT_META_KEYWORDS", &mut row.seo_keywords),
        ] {
            if let Some(v) = seo.get(key) {
                *slot = opt_text(v)
                    .map(|t| t.trim().to_owned())
                    .filter(|t| !t.is_empty());
            }
        }
    }
    if let Some(Value::Object(values)) = fields.get("PROPERTY_VALUES") {
        let props: Map<String, Value> = input::props(props, values)
            .filter_map(|(p, v)| v.map(|v| (p.code.clone(), v)))
            .collect();
        row.props = serde_json::to_string(&props)?;
    }
    Ok(())
}

/// Sections from `IBLOCK_SECTION_ID` and `IBLOCK_SECTION`, the main one first.
/// `None` means links were not passed and do not change.
fn sections(fields: &Map<String, Value>) -> Option<Vec<i64>> {
    let main = fields
        .get("IBLOCK_SECTION_ID")
        .map(|v| input::int(v).unwrap_or(0));
    let list: Option<Vec<i64>> = fields.get("IBLOCK_SECTION").map(|v| match v {
        Value::Array(items) => items.iter().filter_map(input::int).collect(),
        other => input::int(other).into_iter().collect(),
    });
    if main.is_none() && list.is_none() {
        return None;
    }
    let mut out: Vec<i64> = main.into_iter().chain(list.into_iter().flatten()).collect();
    out.retain(|id| *id > 0);
    let mut seen = Vec::new();
    out.retain(|id| {
        let fresh = !seen.contains(id);
        seen.push(*id);
        fresh
    });
    Some(out)
}

/// Infoblock sections from the list, in the original order; foreign and missing ones are dropped.
async fn own_sections(
    conn: &mut SqliteConnection,
    iblock: i64,
    ids: &[i64],
) -> Result<Vec<i64>, DbError> {
    let known: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM sections WHERE iblock_id = ?1 AND id IN (SELECT value FROM json_each(?2))",
    )
    .bind(iblock)
    .bind(serde_json::to_string(ids)?)
    .fetch_all(&mut *conn)
    .await?;
    Ok(ids
        .iter()
        .copied()
        .filter(|id| known.contains(id))
        .collect())
}

async fn url(
    conn: &mut SqliteConnection,
    schema: &IblockSchema,
    sites: &SiteDirs,
    (iblock, id, row): (i64, i64, &Row),
) -> Result<Option<String>, DbError> {
    let section: Option<(String, String)> = match row.section_id {
        Some(sid) => {
            sqlx::query_as("SELECT code, code_path FROM sections WHERE id = ?1")
                .bind(sid)
                .fetch_optional(&mut *conn)
                .await?
        }
        None => None,
    };
    let section = row
        .section_id
        .zip(section.as_ref())
        .map(|(sid, (code, path))| UrlSection {
            id: sid,
            code,
            code_path: path,
        });
    let element = (id, row.code.as_str(), row.xml_id.as_deref());
    Ok(element_url(
        iblock,
        schema,
        sites,
        section.as_ref(),
        element,
    ))
}

pub(super) async fn save(
    db: &Db,
    prepared: &Prepared,
    iblock_id: i64,
    fields: &Map<String, Value>,
    sites: &SiteDirs,
    after: Option<&str>,
) -> Result<i64, DbError> {
    let iblock = load_iblock(db, iblock_id)
        .await?
        .ok_or_else(|| DbError::InvalidArgument("Invalid information block code.<br>".into()))?;
    // The address is built from the mask using the title; without a title there is no address.
    let schema = iblock.header.clone().map(|header| IblockSchema {
        header,
        properties: Vec::new(),
        landings: Vec::new(),
        file: String::new(),
    });
    let mut row = match prepared.id {
        Some(id) => sqlx::query_as::<_, Row>(
            "SELECT section_id, xml_id, code, name, sort, active, active_from, active_to, \
             preview_text, detail_text, preview_text_type, detail_text_type, props, tags, \
             seo_title, seo_description, seo_h1, seo_keywords FROM elements WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(db.read())
        .await?
        .ok_or_else(|| DbError::InvalidArgument(format!("element {id} not found")))?,
        None => Row {
            sort: 500,
            active: true,
            props: "{}".into(),
            ..Row::default()
        },
    };
    apply(&mut row, fields, iblock.props())?;
    let now = db.now_modifier();
    let mut tx = db.write().begin().await?;
    let bindings = match sections(fields) {
        Some(ids) => Some(own_sections(&mut tx, iblock_id, &ids).await?),
        None => None,
    };
    if let Some(ids) = &bindings {
        row.section_id = ids.first().copied();
    }
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO elements (id, iblock_id, section_id, xml_id, code, name, sort, active,
                               active_from, active_to, preview_text, detail_text, props,
                               created_at, updated_at, preview_text_type, detail_text_type, tags,
                               seo_title, seo_description, seo_h1, seo_keywords)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13,
                 datetime('now', ?14), datetime('now', ?14), ?15, ?16, ?17, ?18, ?19, ?20, ?21)
         ON CONFLICT(id) DO UPDATE SET
            section_id = excluded.section_id, xml_id = excluded.xml_id, code = excluded.code,
            name = excluded.name, sort = excluded.sort, active = excluded.active,
            active_from = excluded.active_from, active_to = excluded.active_to,
            preview_text = excluded.preview_text, detail_text = excluded.detail_text,
            preview_text_type = excluded.preview_text_type,
            detail_text_type = excluded.detail_text_type, props = excluded.props,
            tags = excluded.tags, seo_title = excluded.seo_title,
            seo_description = excluded.seo_description, seo_h1 = excluded.seo_h1,
            seo_keywords = excluded.seo_keywords, updated_at = excluded.updated_at
         RETURNING id",
    )
    .bind(prepared.id)
    .bind(iblock_id)
    .bind(row.section_id)
    .bind(&row.xml_id)
    .bind(&row.code)
    .bind(&row.name)
    .bind(row.sort)
    .bind(row.active)
    .bind(&row.active_from)
    .bind(&row.active_to)
    .bind(&row.preview_text)
    .bind(&row.detail_text)
    .bind(&row.props)
    .bind(&now)
    .bind(&row.preview_text_type)
    .bind(&row.detail_text_type)
    .bind(&row.tags)
    .bind(&row.seo_title)
    .bind(&row.seo_description)
    .bind(&row.seo_h1)
    .bind(&row.seo_keywords)
    .fetch_one(&mut *tx)
    .await?;
    // The external code defaults to the ID, as in Bitrix.
    if row.xml_id.is_none() {
        row.xml_id = Some(id.to_string());
    }
    let url = match &schema {
        Some(schema) => url(&mut tx, schema, sites, (iblock_id, id, &row)).await?,
        None => None,
    };
    sqlx::query("UPDATE elements SET xml_id = ?1, url = ?2 WHERE id = ?3")
        .bind(&row.xml_id)
        .bind(url)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if let Some(ids) = bindings {
        sqlx::query("DELETE FROM element_sections WHERE element_id = ?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        for section in ids.iter().skip(1) {
            sqlx::query(
                "INSERT OR IGNORE INTO element_sections (element_id, section_id) VALUES (?1, ?2)",
            )
            .bind(id)
            .bind(section)
            .execute(&mut *tx)
            .await?;
        }
    }
    if let Some(name) = after {
        let mut data = Prepared {
            id: Some(id),
            ..prepared.clone()
        }
        .event_data(fields);
        data["result"] = json!(id);
        queue::push(&mut *tx, name, &data).await?;
    }
    tx.commit().await?;
    Ok(id)
}

/// Infoblock code of an element; `None` if there is no element.
pub async fn iblock_code_of(db: &Db, id: i64) -> Result<Option<String>, DbError> {
    Ok(sqlx::query_scalar(
        "SELECT i.code FROM elements e JOIN iblocks i ON i.id = e.iblock_id WHERE e.id = ?1",
    )
    .bind(id)
    .fetch_optional(db.read())
    .await?)
}

/// Deletes an element; the `after` event with the deleted fields is queued in the same transaction.
/// `None` if there is no element (Bitrix treats that as success).
pub async fn delete(
    db: &Db,
    id: i64,
    after: Option<&str>,
) -> Result<Option<Map<String, Value>>, DbError> {
    let row: Option<(i64, String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT e.iblock_id, i.code, e.code, e.name, e.xml_id \
         FROM elements e JOIN iblocks i ON i.id = e.iblock_id WHERE e.id = ?1",
    )
    .bind(id)
    .fetch_optional(db.read())
    .await?;
    let Some((iblock_id, iblock, code, name, xml_id)) = row else {
        return Ok(None);
    };
    let fields: Map<String, Value> = [
        ("ID", json!(id)),
        ("IBLOCK_ID", json!(iblock_id)),
        ("CODE", json!(code)),
        ("NAME", json!(name)),
        ("XML_ID", json!(xml_id)),
        ("EXTERNAL_ID", json!(xml_id)),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    let mut tx = db.write().begin().await?;
    sqlx::query("DELETE FROM legacy_paths WHERE kind = ?1 AND entity_id = ?2")
        .bind(KIND_ELEMENT)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    for sql in [
        "DELETE FROM element_sections WHERE element_id = ?1",
        "DELETE FROM elements WHERE id = ?1",
    ] {
        sqlx::query(sql).bind(id).execute(&mut *tx).await?;
    }
    if let Some(name) = after {
        let data = json!({ "iblock": iblock, "id": id, "fields": fields });
        queue::push(&mut *tx, name, &data).await?;
    }
    tx.commit().await?;
    Ok(Some(fields))
}
