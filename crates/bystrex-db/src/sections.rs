//! Infoblock sections (a tree).

use serde::Serialize;
use sqlx::FromRow;

use crate::error::DbError;
use crate::pool::Db;

#[derive(Debug, Clone, Default, FromRow, Serialize)]
pub struct SectionRow {
    pub id: i64,
    pub iblock_id: i64,
    pub parent_id: Option<i64>,
    pub xml_id: Option<String>,
    pub code: String,
    pub name: String,
    pub sort: i64,
    pub active: bool,
    pub description: Option<String>,
    pub code_path: String,
    pub url: Option<String>,
    pub seo_title: Option<String>,
    pub seo_description: Option<String>,
    pub seo_h1: Option<String>,
    pub seo_keywords: Option<String>,
}

macro_rules! select_sections {
    ($tail:literal) => {
        concat!(
            "SELECT id, iblock_id, parent_id, xml_id, code, name, sort, active, description, \
             code_path, url, seo_title, seo_description, seo_h1, seo_keywords FROM sections ",
            $tail
        )
    };
}

pub async fn by_id(db: &Db, id: i64) -> Result<Option<SectionRow>, DbError> {
    Ok(
        sqlx::query_as::<_, SectionRow>(select_sections!("WHERE id = ?1"))
            .bind(id)
            .fetch_optional(db.read())
            .await?,
    )
}

pub async fn by_url(db: &Db, url: &str) -> Result<Option<SectionRow>, DbError> {
    Ok(
        sqlx::query_as::<_, SectionRow>(select_sections!("WHERE url = ?1 AND active = 1 LIMIT 1"))
            .bind(url)
            .fetch_optional(db.read())
            .await?,
    )
}

/// Active subsections; `parent_id = None` means top-level sections.
pub async fn children(
    db: &Db,
    iblock_id: i64,
    parent_id: Option<i64>,
) -> Result<Vec<SectionRow>, DbError> {
    Ok(sqlx::query_as::<_, SectionRow>(select_sections!(
        "WHERE iblock_id = ?1 AND parent_id IS ?2 AND active = 1 ORDER BY sort, id"
    ))
    .bind(iblock_id)
    .bind(parent_id)
    .fetch_all(db.read())
    .await?)
}

/// The chain from the root to the section inclusive, for breadcrumbs.
pub async fn chain(db: &Db, id: i64) -> Result<Vec<SectionRow>, DbError> {
    Ok(sqlx::query_as::<_, SectionRow>(
        "WITH RECURSIVE up(id, depth) AS (
            SELECT ?1, 0
            UNION ALL
            SELECT s.parent_id, up.depth + 1 FROM sections s JOIN up ON s.id = up.id
            WHERE s.parent_id IS NOT NULL AND up.depth < 64
         )
         SELECT s.id, s.iblock_id, s.parent_id, s.xml_id, s.code, s.name, s.sort, s.active,
                s.description, s.code_path, s.url, s.seo_title, s.seo_description, s.seo_h1,
                s.seo_keywords
         FROM up JOIN sections s ON s.id = up.id ORDER BY up.depth DESC",
    )
    .bind(id)
    .fetch_all(db.read())
    .await?)
}

/// "Section — parent" pairs of all infoblock sections, for the filter index.
pub async fn parents(db: &Db, iblock_id: i64) -> Result<Vec<(i64, Option<i64>)>, DbError> {
    Ok(sqlx::query_as::<_, (i64, Option<i64>)>(
        "SELECT id, parent_id FROM sections WHERE iblock_id = ?1",
    )
    .bind(iblock_id)
    .fetch_all(db.read())
    .await?)
}

/// All infoblock sections (inactive ones too) as a tree: parent before children,
/// by sort within a level. The second value is the depth, from 0.
pub async fn tree(db: &Db, iblock_id: i64) -> Result<Vec<(SectionRow, usize)>, DbError> {
    let all =
        sqlx::query_as::<_, SectionRow>(select_sections!("WHERE iblock_id = ?1 ORDER BY sort, id"))
            .bind(iblock_id)
            .fetch_all(db.read())
            .await?;
    let ids: std::collections::HashSet<i64> = all.iter().map(|s| s.id).collect();
    let mut out = Vec::with_capacity(all.len());
    // A section with a lost parent counts as a top-level section.
    let mut placed = std::collections::HashSet::new();
    fn walk(
        all: &[SectionRow],
        ids: &std::collections::HashSet<i64>,
        parent: Option<i64>,
        depth: usize,
        placed: &mut std::collections::HashSet<i64>,
        out: &mut Vec<(SectionRow, usize)>,
    ) {
        for s in all {
            let own_parent = s.parent_id.filter(|p| ids.contains(p));
            if own_parent == parent && depth < 64 && placed.insert(s.id) {
                out.push((s.clone(), depth));
                walk(all, ids, Some(s.id), depth + 1, placed, out);
            }
        }
    }
    walk(&all, &ids, None, 0, &mut placed, &mut out);
    Ok(out)
}
