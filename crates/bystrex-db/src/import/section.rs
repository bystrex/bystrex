//! Section import: fields, parent and the previous address.

use std::collections::HashMap;

use bystrex_core::migrate::SectionRecord;
use sqlx::SqliteConnection;

use super::codes::{settle, Table};
use super::legacy::{check_legacy_id, put_legacy};
use super::{iblock_id, section_id, Put};
use crate::paths::KIND_SECTION;

pub(super) async fn put_section(
    conn: &mut SqliteConnection,
    s: &SectionRecord,
    cache: &mut HashMap<String, i64>,
    now_modifier: &str,
    options: super::Options,
) -> Put {
    let Some(iblock) = iblock_id(conn, &s.iblock, cache).await? else {
        return Ok(Err(format!("infoblock \"{}\" not found", s.iblock)));
    };
    let parent = match &s.parent_xml_id {
        None => None,
        Some(xml_id) => match section_id(conn, iblock, xml_id).await? {
            Some(id) => Some(id),
            None => return Ok(Err(format!("parent section \"{xml_id}\" not found"))),
        },
    };
    let found: Option<(i64, String)> =
        sqlx::query_as("SELECT id, code FROM sections WHERE iblock_id = ?1 AND xml_id = ?2")
            .bind(iblock)
            .bind(&s.xml_id)
            .fetch_optional(&mut *conn)
            .await?;
    let existing = found.as_ref().map(|(id, _)| *id);
    if let Err(why) = check_legacy_id(conn, "sections", existing, s.id).await? {
        return Ok(Err(why));
    }
    let code = if options.exchange_codes {
        let found = found.as_ref().map(|(id, code)| (*id, code.as_str()));
        settle(conn, Table::Sections, iblock, found, &s.code, None).await?
    } else {
        s.code.clone()
    };
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO sections (id, iblock_id, parent_id, xml_id, code, name, sort, active,
                               description, seo_title, seo_description, seo_h1, updated_at,
                               seo_keywords)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, datetime('now', ?13), ?14)
         ON CONFLICT(id) DO UPDATE SET
            parent_id = excluded.parent_id, code = excluded.code, name = excluded.name,
            sort = excluded.sort, active = excluded.active, description = excluded.description,
            seo_title = excluded.seo_title, seo_description = excluded.seo_description,
            seo_h1 = excluded.seo_h1, seo_keywords = excluded.seo_keywords,
            updated_at = excluded.updated_at
         RETURNING id",
    )
    .bind(existing.or(s.id))
    .bind(iblock)
    .bind(parent)
    .bind(&s.xml_id)
    .bind(&code)
    .bind(&s.name)
    .bind(s.sort)
    .bind(s.active)
    .bind(&s.description)
    .bind(&s.seo.title)
    .bind(&s.seo.description)
    .bind(&s.seo.h1)
    .bind(now_modifier)
    .bind(&s.seo.keywords)
    .fetch_one(&mut *conn)
    .await?;
    put_legacy(conn, s.legacy_path.as_deref(), KIND_SECTION, id).await?;
    Ok(Ok(existing.is_none()))
}
