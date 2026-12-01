//! Element import: fields, additional sections and the previous address.

use std::collections::HashMap;

use bystrex_core::migrate::ElementRecord;
use sqlx::SqliteConnection;

use super::codes::{settle, Table};
use super::legacy::{check_legacy_id, put_legacy};
use super::lookups::Lookups;
use super::{iblock_id, Put};
use crate::error::DbError;
use crate::paths::KIND_ELEMENT;

pub(super) async fn put_element(
    conn: &mut SqliteConnection,
    e: &ElementRecord,
    cache: &mut HashMap<String, i64>,
    lookups: &mut Lookups,
    now_modifier: &str,
    options: super::Options,
) -> Put {
    let Some(iblock) = iblock_id(conn, &e.iblock, cache).await? else {
        return Ok(Err(format!("infoblock \"{}\" not found", e.iblock)));
    };
    let section = match &e.section_xml_id {
        None => None,
        Some(xml_id) => match lookups.section(conn, iblock, xml_id).await? {
            Some(id) => Some(id),
            None => return Ok(Err(format!("section \"{xml_id}\" not found"))),
        },
    };
    // The previous element, its code and whether the new code is taken by another one: from what was
    // loaded at the start of the batch, otherwise with one query.
    let (existing, old_code, base_taken) = match lookups.known.before(iblock, &e.xml_id, &e.code) {
        Some(b) => (b.existing, b.old_code, b.base_taken),
        None => {
            sqlx::query_as(
                "SELECT (SELECT id FROM elements WHERE iblock_id = ?1 AND xml_id = ?2),
                    (SELECT code FROM elements WHERE iblock_id = ?1 AND xml_id = ?2),
                    EXISTS (SELECT 1 FROM elements
                            WHERE iblock_id = ?1 AND code = ?3 AND xml_id IS NOT ?2)",
            )
            .bind(iblock)
            .bind(&e.xml_id)
            .bind(&e.code)
            .fetch_one(&mut *conn)
            .await?
        }
    };
    if let Err(why) = check_legacy_id(conn, "elements", existing, e.id).await? {
        return Ok(Err(why));
    }
    for kind in [&e.preview_text_type, &e.detail_text_type]
        .into_iter()
        .flatten()
    {
        if kind != "text" && kind != "html" {
            return Ok(Err(format!("text type \"{kind}\": expected text or html")));
        }
    }
    let code = if options.exchange_codes {
        let found = existing.zip(old_code.as_deref());
        settle(
            conn,
            Table::Elements,
            iblock,
            found,
            &e.code,
            Some(base_taken),
        )
        .await?
    } else {
        e.code.clone()
    };
    let props = serde_json::to_string(&e.props)?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO elements (id, iblock_id, section_id, xml_id, code, name, sort, active,
                               active_from, preview_text, detail_text, props,
                               seo_title, seo_description, seo_h1, active_to,
                               created_at, updated_at, preview_text_type, detail_text_type,
                               preview_picture, detail_picture, tags, seo_keywords)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                 COALESCE(?17, datetime('now', ?19)), COALESCE(?18, datetime('now', ?19)),
                 ?20, ?21, (SELECT id FROM media_items WHERE id = ?22),
                 (SELECT id FROM media_items WHERE id = ?23), ?24, ?25)
         ON CONFLICT(id) DO UPDATE SET
            section_id = excluded.section_id, code = excluded.code, name = excluded.name,
            sort = excluded.sort, active = excluded.active, active_from = excluded.active_from,
            preview_text = excluded.preview_text, detail_text = excluded.detail_text,
            props = excluded.props, seo_title = excluded.seo_title,
            seo_description = excluded.seo_description, seo_h1 = excluded.seo_h1,
            active_to = excluded.active_to,
            preview_text_type = excluded.preview_text_type,
            detail_text_type = excluded.detail_text_type,
            preview_picture = excluded.preview_picture,
            detail_picture = excluded.detail_picture,
            tags = excluded.tags, seo_keywords = excluded.seo_keywords,
            created_at = COALESCE(?17, elements.created_at, excluded.created_at),
            updated_at = excluded.updated_at
         RETURNING id",
    )
    .bind(existing.or(e.id))
    .bind(iblock)
    .bind(section)
    .bind(&e.xml_id)
    .bind(&code)
    .bind(&e.name)
    .bind(e.sort)
    .bind(e.active)
    .bind(&e.active_from)
    .bind(&e.preview_text)
    .bind(&e.detail_text)
    .bind(props)
    .bind(&e.seo.title)
    .bind(&e.seo.description)
    .bind(&e.seo.h1)
    .bind(&e.active_to)
    .bind(&e.created_at)
    .bind(&e.updated_at)
    .bind(now_modifier)
    .bind(&e.preview_text_type)
    .bind(&e.detail_text_type)
    .bind(e.preview_picture)
    .bind(e.detail_picture)
    .bind(e.tags.as_deref().and_then(bystrex_core::tags::normalize))
    .bind(&e.seo.keywords)
    .fetch_one(&mut *conn)
    .await?;
    lookups.known.written(iblock, id, &e.xml_id, &code);
    // A new element without a previous ID has no additional sections yet.
    if existing.is_some() || e.id.is_some() {
        sqlx::query("DELETE FROM element_sections WHERE element_id = ?1")
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    put_extra_sections(conn, lookups, id, iblock, section, &e.extra_section_xml_ids).await?;
    put_legacy(conn, e.legacy_path.as_deref(), KIND_ELEMENT, id).await?;
    Ok(Ok(existing.is_none()))
}

/// Additional sections of an element; ones not found are skipped with a warning.
async fn put_extra_sections(
    conn: &mut SqliteConnection,
    lookups: &mut Lookups,
    element: i64,
    iblock: i64,
    main: Option<i64>,
    xml_ids: &[String],
) -> Result<(), DbError> {
    for xml_id in xml_ids {
        match lookups.section(conn, iblock, xml_id).await? {
            Some(id) if Some(id) != main => {
                sqlx::query(
                    "INSERT OR IGNORE INTO element_sections (element_id, section_id) VALUES (?1, ?2)",
                )
                .bind(element)
                .bind(id)
                .execute(&mut *conn)
                .await?;
            }
            Some(_) => {}
            None => tracing::warn!(element, xml_id, "additional section not found"),
        }
    }
    Ok(())
}
