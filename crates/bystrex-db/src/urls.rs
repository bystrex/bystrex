//! Recomputing section and element addresses from the infoblock's SEF masks.
//!
//! The address is stored next to the entity, so mask routing is a single
//! index lookup rather than trying regular expressions in turn.

use std::collections::HashMap;

use bystrex_core::schema::IblockSchema;
use bystrex_core::sites::SiteDirs;
use bystrex_core::urlmask::MaskVars;
use serde_json::json;

use crate::error::DbError;
use crate::pool::Db;

/// Batch size of a bulk write: there is one writer, and it must not be held long.
pub const BATCH: usize = 500;

struct SectionInfo {
    code: String,
    /// Codes from the root to the section inclusive.
    path: Vec<String>,
}

/// Macro values shared by the infoblock.
fn iblock_vars<'a>(iblock_id: i64, schema: &'a IblockSchema, sites: &'a SiteDirs) -> MaskVars<'a> {
    MaskVars {
        site_dir: sites.of(&schema.header),
        iblock_type_id: schema.header.type_id.as_deref().unwrap_or(""),
        iblock_id: Some(iblock_id),
        iblock_code: &schema.header.code,
        iblock_external_id: schema.header.xml_id.as_deref().unwrap_or(""),
        ..MaskVars::default()
    }
}

pub async fn rebuild(
    db: &Db,
    iblock_id: i64,
    schema: &IblockSchema,
    sites: &SiteDirs,
) -> Result<(), DbError> {
    let sections = rebuild_sections(db, iblock_id, schema, sites).await?;
    rebuild_elements(db, iblock_id, schema, sites, &sections).await
}

async fn rebuild_sections(
    db: &Db,
    iblock_id: i64,
    schema: &IblockSchema,
    sites: &SiteDirs,
) -> Result<HashMap<i64, SectionInfo>, DbError> {
    type Row = (
        i64,
        Option<i64>,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, parent_id, code, xml_id, code_path, url FROM sections WHERE iblock_id = ?1",
    )
    .bind(iblock_id)
    .fetch_all(db.read())
    .await?;
    let parents: HashMap<i64, (Option<i64>, &str)> = rows
        .iter()
        .map(|(id, parent, code, ..)| (*id, (*parent, code.as_str())))
        .collect();
    let mask = schema.section_mask();
    let base = iblock_vars(iblock_id, schema, sites);
    let mut out = HashMap::with_capacity(rows.len());
    let mut updates = Vec::with_capacity(rows.len());
    for (id, _, code, xml_id, old_path, old_url) in &rows {
        let mut chain = vec![code.as_str()];
        let mut cursor = parents.get(id).and_then(|(p, _)| *p);
        // The depth limit protects against a cycle in the section tree.
        while let (Some(pid), true) = (cursor, chain.len() < 64) {
            match parents.get(&pid) {
                Some((next, pcode)) => {
                    chain.push(pcode);
                    cursor = *next;
                }
                None => break,
            }
        }
        chain.reverse();
        let code_path = chain.join("/");
        let url = mask.as_ref().map(|m| {
            m.render_path(&MaskVars {
                section_id: Some(*id),
                section_code: code,
                section_path: &chain,
                external_id: xml_id.as_deref().unwrap_or(""),
                ..base
            })
        });
        out.insert(
            *id,
            SectionInfo {
                code: code.clone(),
                path: chain.iter().map(|c| (*c).to_owned()).collect(),
            },
        );
        if old_path.as_deref() != Some(code_path.as_str()) || *old_url != url {
            updates.push(json!([id, code_path, url]));
        }
    }
    for chunk in updates.chunks(BATCH) {
        sqlx::query(
            "UPDATE sections SET code_path = j.value ->> '$[1]', url = j.value ->> '$[2]'
             FROM json_each(?1) AS j WHERE sections.id = j.value ->> '$[0]'",
        )
        .bind(serde_json::to_string(chunk)?)
        .execute(db.write())
        .await?;
    }
    Ok(out)
}

/// A batch of infoblock elements after `id`. `+iblock_id`: without statistics SQLite
/// took the infoblock index and sorted the whole infoblock on every batch,
/// making the walk quadratic. This way it goes by the primary key.
#[doc(hidden)]
pub const ELEMENTS_PAGE: &str = "SELECT id, section_id, code, xml_id, url FROM elements
     WHERE +iblock_id = ?1 AND id > ?2 ORDER BY id LIMIT ?3";

async fn rebuild_elements(
    db: &Db,
    iblock_id: i64,
    schema: &IblockSchema,
    sites: &SiteDirs,
    sections: &HashMap<i64, SectionInfo>,
) -> Result<(), DbError> {
    let mask = schema.element_mask();
    let base = iblock_vars(iblock_id, schema, sites);
    let mut last_id = 0i64;
    loop {
        type Row = (i64, Option<i64>, String, Option<String>, Option<String>);
        let rows: Vec<Row> = sqlx::query_as(ELEMENTS_PAGE)
            .bind(iblock_id)
            .bind(last_id)
            .bind(BATCH as i64)
            .fetch_all(db.read())
            .await?;
        let Some(last) = rows.last() else {
            return Ok(());
        };
        last_id = last.0;
        let mut changed = Vec::new();
        for (id, section_id, code, xml_id, old) in &rows {
            let section = section_id.and_then(|sid| sections.get(&sid));
            let path: Vec<&str> = section
                .map(|s| s.path.iter().map(String::as_str).collect())
                .unwrap_or_default();
            let url = mask.as_ref().map(|m| {
                m.render_path(&MaskVars {
                    section_id: *section_id,
                    section_code: section.map_or("", |s| s.code.as_str()),
                    section_path: &path,
                    element_id: Some(*id),
                    element_code: code,
                    external_id: xml_id.as_deref().unwrap_or(""),
                    ..base
                })
            });
            // Unchanged addresses are not written: a repeated exchange touches nothing.
            if *old != url {
                changed.push(json!([id, url]));
            }
        }
        if !changed.is_empty() {
            sqlx::query(
                "UPDATE elements SET url = j.value ->> '$[1]'
                 FROM json_each(?1) AS j WHERE elements.id = j.value ->> '$[0]'",
            )
            .bind(serde_json::to_string(&changed)?)
            .execute(db.write())
            .await?;
        }
    }
}

/// The element's main section for the address: ID, code and the code path from the root (`a/b/c`).
pub(crate) struct UrlSection<'a> {
    pub id: i64,
    pub code: &'a str,
    pub code_path: &'a str,
}

/// Address of one element by the infoblock mask; `None` if there is no mask.
pub(crate) fn element_url(
    iblock_id: i64,
    schema: &IblockSchema,
    sites: &SiteDirs,
    section: Option<&UrlSection<'_>>,
    (id, code, xml_id): (i64, &str, Option<&str>),
) -> Option<String> {
    let path: Vec<&str> = section
        .map(|s| s.code_path.split('/').filter(|c| !c.is_empty()).collect())
        .unwrap_or_default();
    schema.element_mask().map(|m| {
        m.render_path(&MaskVars {
            section_id: section.map(|s| s.id),
            section_code: section.map_or("", |s| s.code),
            section_path: &path,
            element_id: Some(id),
            element_code: code,
            external_id: xml_id.unwrap_or(""),
            ..iblock_vars(iblock_id, schema, sites)
        })
    })
}
