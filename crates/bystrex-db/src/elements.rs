//! Infoblock elements.

use serde::Serialize;
use serde_json::{Map, Value};
use sqlx::FromRow;

use crate::error::DbError;
use crate::pool::Db;

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct ElementRow {
    pub id: i64,
    pub iblock_id: i64,
    pub section_id: Option<i64>,
    pub xml_id: Option<String>,
    pub code: String,
    pub name: String,
    pub sort: i64,
    pub active: bool,
    pub active_from: Option<String>,
    pub active_to: Option<String>,
    pub preview_text: Option<String>,
    pub detail_text: Option<String>,
    /// Property values: a JSON object as text.
    #[serde(skip)]
    pub props: String,
    pub url: Option<String>,
    pub seo_title: Option<String>,
    pub seo_description: Option<String>,
    pub seo_h1: Option<String>,
    /// `text` or `html`; `None` means by content.
    pub preview_text_type: Option<String>,
    pub detail_text_type: Option<String>,
    /// Images: media library file IDs.
    pub preview_picture: Option<i64>,
    pub detail_picture: Option<i64>,
    /// Modification date, site local time.
    pub updated_at: Option<String>,
    /// Tags separated by a comma and a space: `office, city`.
    pub tags: Option<String>,
    pub seo_keywords: Option<String>,
}

impl ElementRow {
    pub fn props_map(&self) -> Map<String, Value> {
        match serde_json::from_str(&self.props) {
            Ok(Value::Object(map)) => map,
            _ => Map::new(),
        }
    }
}

macro_rules! select_elements {
    ($tail:literal) => {
        concat!(
            "SELECT id, iblock_id, section_id, xml_id, code, name, sort, active, active_from, active_to, \
             preview_text, detail_text, props, url, seo_title, seo_description, seo_h1, \
             preview_text_type, detail_text_type, preview_picture, detail_picture, updated_at, tags, seo_keywords \
             FROM elements ",
            $tail
        )
    };
}

/// Activity by dates: the start has come and the end has not passed. Dates are the site's
/// local time; the `?n` parameter is the offset from UTC (`Db::now_modifier`).
/// An unrecognized date does not hide the element.
macro_rules! in_dates {
    ($n:literal) => {
        concat!(
            "NOT COALESCE(datetime(active_from) > datetime('now', ?",
            $n,
            "), 0) AND NOT COALESCE(datetime(active_to) < datetime('now', ?",
            $n,
            "), 0)"
        )
    };
}

pub async fn by_id(db: &Db, id: i64) -> Result<Option<ElementRow>, DbError> {
    Ok(
        sqlx::query_as::<_, ElementRow>(select_elements!("WHERE id = ?1"))
            .bind(id)
            .fetch_optional(db.read())
            .await?,
    )
}

pub async fn by_url(db: &Db, url: &str) -> Result<Option<ElementRow>, DbError> {
    Ok(sqlx::query_as::<_, ElementRow>(concat!(
        select_elements!("WHERE url = ?1 AND active = 1 AND "),
        in_dates!(2),
        " LIMIT 1"
    ))
    .bind(url)
    .bind(db.now_modifier())
    .fetch_optional(db.read())
    .await?)
}

/// Section `?2` and all its subsections.
macro_rules! subtree {
    () => {
        "WITH RECURSIVE sub(id) AS (
            SELECT ?2 UNION ALL SELECT s.id FROM sections s JOIN sub ON s.parent_id = sub.id
        ) SELECT id FROM sub"
    };
}

/// The condition "the element is in the section or its subsections", main or additional;
/// `?2 IS NULL` means the whole infoblock.
macro_rules! in_section {
    () => {
        concat!(
            "iblock_id = ?1 AND active = 1 AND ",
            in_dates!(3),
            " AND (?2 IS NULL OR section_id IN (",
            subtree!(),
            ") OR id IN (SELECT element_id FROM element_sections WHERE section_id IN (",
            subtree!(),
            ")))"
        )
    };
}

const LIST_SQL: &str = concat!(
    "SELECT id, iblock_id, section_id, xml_id, code, name, sort, active, active_from, active_to, \
     preview_text, detail_text, props, url, seo_title, seo_description, seo_h1, \
     preview_text_type, detail_text_type, preview_picture, detail_picture, updated_at, tags, seo_keywords \
     FROM elements WHERE ",
    in_section!(),
    " ORDER BY sort, active_from DESC, id DESC LIMIT ?4 OFFSET ?5"
);

const COUNT_SQL: &str = concat!("SELECT COUNT(*) FROM elements WHERE ", in_section!());

/// Active elements of an infoblock: by sort, then newest first.
/// With a section, subsections are included.
pub async fn list(
    db: &Db,
    iblock_id: i64,
    section_id: Option<i64>,
    limit: u32,
    offset: u64,
) -> Result<Vec<ElementRow>, DbError> {
    Ok(sqlx::query_as::<_, ElementRow>(LIST_SQL)
        .bind(iblock_id)
        .bind(section_id)
        .bind(db.now_modifier())
        .bind(i64::from(limit))
        .bind(i64::try_from(offset).unwrap_or(i64::MAX))
        .fetch_all(db.read())
        .await?)
}

pub async fn count(db: &Db, iblock_id: i64, section_id: Option<i64>) -> Result<u64, DbError> {
    let n: i64 = sqlx::query_scalar(COUNT_SQL)
        .bind(iblock_id)
        .bind(section_id)
        .bind(db.now_modifier())
        .fetch_one(db.read())
        .await?;
    Ok(u64::try_from(n).unwrap_or(0))
}

/// A batch of active elements for [`batch_after`]. The walk goes by the primary
/// key (`+` disables indexes on conditions): with an index on the infoblock every
/// batch would sort the whole infoblock again.
#[doc(hidden)]
pub const ACTIVE_PAGE: &str =
    select_elements!("WHERE +iblock_id = ?1 AND +active = 1 AND id > ?2 ORDER BY id LIMIT ?3");

/// Active elements of an infoblock with `id` greater than `after`, by ascending `id`:
/// a paged walk for building the index.
pub async fn batch_after(
    db: &Db,
    iblock_id: i64,
    after: i64,
    limit: u32,
) -> Result<Vec<ElementRow>, DbError> {
    Ok(sqlx::query_as::<_, ElementRow>(ACTIVE_PAGE)
        .bind(iblock_id)
        .bind(after)
        .bind(i64::from(limit))
        .fetch_all(db.read())
        .await?)
}

/// Active elements by a list of `id`s in the same order; missing ones are skipped.
pub async fn by_ids(db: &Db, ids: &[i64]) -> Result<Vec<ElementRow>, DbError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let list = serde_json::to_string(ids)?;
    let rows = sqlx::query_as::<_, ElementRow>(select_elements!(
        "WHERE active = 1 AND id IN (SELECT value FROM json_each(?1))"
    ))
    .bind(list)
    .fetch_all(db.read())
    .await?;
    let mut by_id: std::collections::HashMap<i64, ElementRow> =
        rows.into_iter().map(|r| (r.id, r)).collect();
    Ok(ids.iter().filter_map(|id| by_id.remove(id)).collect())
}

/// Like [`by_ids`], but only active ones and by dates: linked elements in a template.
pub async fn visible_by_ids(db: &Db, ids: &[i64]) -> Result<Vec<ElementRow>, DbError> {
    let rows = by_ids(db, ids).await?;
    if rows.is_empty() {
        return Ok(rows);
    }
    let list = serde_json::to_string(&rows.iter().map(|r| r.id).collect::<Vec<_>>())?;
    let visible: Vec<i64> = sqlx::query_scalar(concat!(
        "SELECT id FROM elements WHERE id IN (SELECT value FROM json_each(?1)) AND ",
        in_dates!("2")
    ))
    .bind(list)
    .bind(db.now_modifier())
    .fetch_all(db.read())
    .await?;
    Ok(rows
        .into_iter()
        .filter(|r| visible.contains(&r.id))
        .collect())
}

/// Sections of an element: the main one first, then additional ones by ID.
pub async fn section_ids(db: &Db, id: i64) -> Result<Vec<i64>, DbError> {
    let main: Option<Option<i64>> =
        sqlx::query_scalar("SELECT section_id FROM elements WHERE id = ?1")
            .bind(id)
            .fetch_optional(db.read())
            .await?;
    let mut out: Vec<i64> = main.flatten().into_iter().collect();
    let extra: Vec<i64> = sqlx::query_scalar(
        "SELECT section_id FROM element_sections WHERE element_id = ?1 ORDER BY section_id",
    )
    .bind(id)
    .fetch_all(db.read())
    .await?;
    out.extend(extra.into_iter().filter(|s| Some(*s) != main.flatten()));
    Ok(out)
}
