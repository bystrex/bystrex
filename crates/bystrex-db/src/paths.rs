//! Previous addresses (`legacy_path`) and redirect rules.

use sqlx::FromRow;

use crate::error::DbError;
use crate::pool::Db;

pub const KIND_SECTION: &str = "section";
pub const KIND_ELEMENT: &str = "element";

#[derive(Debug, Clone, FromRow, PartialEq, Eq)]
pub struct LegacyTarget {
    pub kind: String,
    pub entity_id: i64,
}

#[derive(Debug, Clone, FromRow, PartialEq, Eq)]
pub struct RedirectRow {
    pub from_path: String,
    pub to_path: String,
    pub code: i64,
    pub is_prefix: bool,
}

/// Exact match of a previous address to an entity.
pub async fn resolve_legacy(db: &Db, path: &str) -> Result<Option<LegacyTarget>, DbError> {
    Ok(sqlx::query_as::<_, LegacyTarget>(
        "SELECT kind, entity_id FROM legacy_paths WHERE site = '' AND path = ?1",
    )
    .bind(path)
    .fetch_optional(db.read())
    .await?)
}

/// Redirect rule for a path: exact first, then the longest prefix.
/// For a prefix rule the rest of the path is carried into the target address.
pub async fn find_redirect(db: &Db, path: &str) -> Result<Option<(String, u16)>, DbError> {
    let row = sqlx::query_as::<_, RedirectRow>(
        "SELECT from_path, to_path, code, is_prefix FROM redirects
         WHERE (is_prefix = 0 AND from_path = ?1)
            OR (is_prefix = 1 AND substr(?1, 1, length(from_path)) = from_path)
         ORDER BY is_prefix, length(from_path) DESC LIMIT 1",
    )
    .bind(path)
    .fetch_optional(db.read())
    .await?;
    Ok(row.map(|r| {
        let code = u16::try_from(r.code).unwrap_or(301);
        if r.is_prefix {
            let tail = path.get(r.from_path.len()..).unwrap_or("");
            (format!("{}{tail}", r.to_path), code)
        } else {
            (r.to_path, code)
        }
    }))
}

pub async fn all_redirects(db: &Db) -> Result<Vec<RedirectRow>, DbError> {
    Ok(sqlx::query_as::<_, RedirectRow>(
        "SELECT from_path, to_path, code, is_prefix FROM redirects ORDER BY from_path",
    )
    .fetch_all(db.read())
    .await?)
}

/// Parses a rule entry: a trailing `*` means a prefix rule.
/// Returns (from, to, is prefix).
pub fn split_rule<'a>(from: &'a str, to: &'a str) -> (&'a str, &'a str, bool) {
    match from.strip_suffix('*') {
        Some(prefix) => (prefix, to.strip_suffix('*').unwrap_or(to), true),
        None => (from, to, false),
    }
}

/// A previous address with what is expected at it: the new address and the exported SEO values.
#[derive(Debug, Clone, FromRow, PartialEq, Eq)]
pub struct LegacyRow {
    pub path: String,
    pub kind: String,
    pub entity_id: i64,
    pub url: Option<String>,
    pub active: Option<bool>,
    pub seo_title: Option<String>,
    pub seo_description: Option<String>,
    pub seo_h1: Option<String>,
    pub seo_keywords: Option<String>,
}

/// All previous addresses of sections and elements, for `bystrex migrate verify`.
pub async fn all_legacy(db: &Db) -> Result<Vec<LegacyRow>, DbError> {
    Ok(sqlx::query_as::<_, LegacyRow>(
        "SELECT l.path, l.kind, l.entity_id,
                COALESCE(e.url, s.url) AS url,
                COALESCE(e.active, s.active) AS active,
                COALESCE(e.seo_title, s.seo_title) AS seo_title,
                COALESCE(e.seo_description, s.seo_description) AS seo_description,
                COALESCE(e.seo_h1, s.seo_h1) AS seo_h1,
                COALESCE(e.seo_keywords, s.seo_keywords) AS seo_keywords
         FROM legacy_paths l
         LEFT JOIN elements e ON l.kind = 'element' AND e.id = l.entity_id
         LEFT JOIN sections s ON l.kind = 'section' AND s.id = l.entity_id
         WHERE l.site = ''
         ORDER BY l.path",
    )
    .fetch_all(db.read())
    .await?)
}
