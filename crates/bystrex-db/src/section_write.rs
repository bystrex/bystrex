//! Writing sections: adding, updating, deleting a subtree. After a write
//! the code path and the addresses of the infoblock's sections and elements are recomputed.

use bystrex_core::schema::IblockSchema;
use bystrex_core::sites::SiteDirs;

use crate::error::DbError;
use crate::pool::Db;
use crate::urls;

#[derive(Debug, Clone, Default)]
pub struct SectionInput {
    pub iblock_id: i64,
    pub parent_id: Option<i64>,
    pub name: String,
    pub code: String,
    pub xml_id: Option<String>,
    pub sort: i64,
    pub active: bool,
    pub description: Option<String>,
    pub seo_title: Option<String>,
    pub seo_description: Option<String>,
    pub seo_h1: Option<String>,
    pub seo_keywords: Option<String>,
}

/// Sections of a subtree: the section itself and all nested ones.
pub async fn subtree(db: &Db, id: i64) -> Result<Vec<i64>, DbError> {
    Ok(sqlx::query_scalar(
        "WITH RECURSIVE t(id) AS (SELECT ?1 UNION ALL \
           SELECT s.id FROM sections s JOIN t ON s.parent_id = t.id) \
         SELECT id FROM t",
    )
    .bind(id)
    .fetch_all(db.read())
    .await?)
}

async fn check(db: &Db, id: Option<i64>, input: &SectionInput) -> Result<Vec<String>, DbError> {
    let mut errors = Vec::new();
    if input.name.trim().is_empty() {
        errors.push("The \"Name\" field is not filled in.".to_owned());
    }
    if let Some(parent) = input.parent_id {
        let iblock: Option<i64> =
            sqlx::query_scalar("SELECT iblock_id FROM sections WHERE id = ?1")
                .bind(parent)
                .fetch_optional(db.read())
                .await?;
        if iblock != Some(input.iblock_id) {
            errors.push("The parent section was not found in this infoblock.".to_owned());
        } else if let Some(id) = id {
            if subtree(db, id).await?.contains(&parent) {
                errors
                    .push("A section cannot be nested in itself or in its subsection.".to_owned());
            }
        }
    }
    if let Some(xml_id) = &input.xml_id {
        let taken: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sections WHERE iblock_id = ?1 AND xml_id = ?2 \
             AND id IS NOT ?3)",
        )
        .bind(input.iblock_id)
        .bind(xml_id)
        .bind(id)
        .fetch_one(db.read())
        .await?;
        if taken {
            errors.push(format!(
                "A section with external code \"{xml_id}\" already exists."
            ));
        }
    }
    Ok(errors)
}

/// Saves a section. `Ok(Err(..))` means input errors; nothing is written.
pub async fn save(
    db: &Db,
    id: Option<i64>,
    input: &SectionInput,
    schema: &IblockSchema,
    sites: &SiteDirs,
) -> Result<Result<i64, Vec<String>>, DbError> {
    let errors = check(db, id, input).await?;
    if !errors.is_empty() {
        return Ok(Err(errors));
    }
    let query = match id {
        Some(_) => {
            "UPDATE sections SET parent_id = ?2, name = ?3, code = ?4, xml_id = ?5, sort = ?6, \
               active = ?7, description = ?8, seo_title = ?9, seo_description = ?10, \
               seo_h1 = ?11, updated_at = datetime('now', ?13), seo_keywords = ?14 \
             WHERE id = ?1 AND iblock_id = ?12 RETURNING id"
        }
        None => {
            "INSERT INTO sections (parent_id, name, code, xml_id, sort, active, description, \
               seo_title, seo_description, seo_h1, iblock_id, updated_at, seo_keywords) \
             VALUES (?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, datetime('now', ?13), ?14) \
             RETURNING id"
        }
    };
    let saved: Option<i64> = sqlx::query_scalar(query)
        .bind(id)
        .bind(input.parent_id)
        .bind(input.name.trim())
        .bind(input.code.trim())
        .bind(&input.xml_id)
        .bind(input.sort)
        .bind(input.active)
        .bind(&input.description)
        .bind(&input.seo_title)
        .bind(&input.seo_description)
        .bind(&input.seo_h1)
        .bind(input.iblock_id)
        .bind(db.now_modifier())
        .bind(&input.seo_keywords)
        .fetch_optional(db.write())
        .await?;
    let Some(saved) = saved else {
        return Ok(Err(vec!["Section not found.".to_owned()]));
    };
    urls::rebuild(db, input.iblock_id, schema, sites).await?;
    Ok(Ok(saved))
}

/// Elements that would be left without a section after deleting the subtree:
/// all their links point to sections of the subtree.
pub async fn orphans(db: &Db, sections: &[i64]) -> Result<Vec<i64>, DbError> {
    if sections.is_empty() {
        return Ok(Vec::new());
    }
    let list = serde_json::to_string(sections)?;
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT es.element_id FROM element_sections es \
         WHERE es.section_id IN (SELECT value FROM json_each(?1)) \
           AND NOT EXISTS (SELECT 1 FROM element_sections o WHERE o.element_id = es.element_id \
                           AND o.section_id NOT IN (SELECT value FROM json_each(?1))) \
         UNION SELECT id FROM elements WHERE section_id IN (SELECT value FROM json_each(?1)) \
           AND NOT EXISTS (SELECT 1 FROM element_sections o WHERE o.element_id = elements.id \
                           AND o.section_id NOT IN (SELECT value FROM json_each(?1)))",
    )
    .bind(list)
    .fetch_all(db.read())
    .await?)
}

/// Deletes sections (the caller deletes elements, with events) and recomputes addresses.
pub async fn delete(
    db: &Db,
    sections: &[i64],
    iblock_id: i64,
    schema: &IblockSchema,
    sites: &SiteDirs,
) -> Result<(), DbError> {
    let list = serde_json::to_string(sections)?;
    let mut tx = db.write().begin().await?;
    sqlx::query(
        "DELETE FROM legacy_paths WHERE kind = 'section' \
         AND entity_id IN (SELECT value FROM json_each(?1))",
    )
    .bind(&list)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM sections WHERE iblock_id = ?2 AND id IN (SELECT value FROM json_each(?1))",
    )
    .bind(&list)
    .bind(iblock_id)
    .execute(&mut *tx)
    .await?;
    // The main section of the remaining elements comes from their other links.
    sqlx::query(
        "UPDATE elements SET section_id = \
           (SELECT MIN(section_id) FROM element_sections WHERE element_id = elements.id) \
         WHERE iblock_id = ?1 AND section_id IS NULL",
    )
    .bind(iblock_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    urls::rebuild(db, iblock_id, schema, sites).await
}

/// For the section list: `(id, elements, subsections)` of every infoblock section.
pub async fn counts(db: &Db, iblock_id: i64) -> Result<Vec<(i64, i64, i64)>, DbError> {
    Ok(sqlx::query_as(
        "SELECT s.id, \
           (SELECT COUNT(*) FROM element_sections es WHERE es.section_id = s.id), \
           (SELECT COUNT(*) FROM sections c WHERE c.parent_id = s.id) \
         FROM sections s WHERE s.iblock_id = ?1",
    )
    .bind(iblock_id)
    .fetch_all(db.read())
    .await?)
}
