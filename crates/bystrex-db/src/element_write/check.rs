//! Built-in element write checks: errors accumulate
//! in a fixed order and do not stop the check.

use bystrex_core::schema::IblockHeader;
use serde_json::{Map, Value};

use super::input::{self, get, is_empty, text};
use super::Prepared;
use crate::error::DbError;
use crate::getlist::model::Iblock;
use crate::getlist::value::strict_site_date;
use crate::pool::Db;

const BAD_IBLOCK: &str = "Invalid information block code.";

/// Element field names for the required-field message.
fn field_name(code: &str) -> &str {
    match code {
        "NAME" => "Name",
        "CODE" => "Symbolic code",
        "XML_ID" | "EXTERNAL_ID" => "External code",
        "SORT" => "Sort",
        "ACTIVE_FROM" | "DATE_ACTIVE_FROM" => "Active from",
        "ACTIVE_TO" | "DATE_ACTIVE_TO" => "Active to",
        "PREVIEW_TEXT" => "Preview text",
        "PREVIEW_PICTURE" => "Preview picture",
        "DETAIL_TEXT" => "Detail text",
        "DETAIL_PICTURE" => "Detail picture",
        "IBLOCK_SECTION" => "Sections",
        "TAGS" => "Tags",
        other => other,
    }
}

/// Field synonyms in the passed data.
fn aliases(code: &str) -> Vec<&str> {
    match code {
        "XML_ID" | "EXTERNAL_ID" => vec!["XML_ID", "EXTERNAL_ID"],
        "ACTIVE_FROM" | "DATE_ACTIVE_FROM" => vec!["ACTIVE_FROM", "DATE_ACTIVE_FROM"],
        "ACTIVE_TO" | "DATE_ACTIVE_TO" => vec!["ACTIVE_TO", "DATE_ACTIVE_TO"],
        "IBLOCK_SECTION" => vec!["IBLOCK_SECTION", "IBLOCK_SECTION_ID"],
        other => vec![other],
    }
}

pub(crate) async fn load_iblock(db: &Db, id: i64) -> Result<Option<Iblock>, DbError> {
    let row: Option<(String, String, String)> =
        sqlx::query_as("SELECT code, name, schema_json FROM iblocks WHERE id = ?1")
            .bind(id)
            .fetch_optional(db.read())
            .await?;
    Ok(row.map(|(code, name, json)| Iblock::from_json(code, name, &json)))
}

/// A date was passed non-empty but not in the site format.
fn bad_date(fields: &Map<String, Value>, keys: &[&str]) -> bool {
    get(fields, keys).is_some_and(|v| !is_empty(v) && strict_site_date(&text(v)).is_none())
}

async fn code_taken(db: &Db, iblock: i64, code: &str, own: Option<i64>) -> Result<bool, DbError> {
    let other: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM elements WHERE iblock_id = ?1 AND lower(code) = lower(?2) \
         AND id <> COALESCE(?3, -1) LIMIT 1",
    )
    .bind(iblock)
    .bind(code)
    .bind(own)
    .fetch_optional(db.read())
    .await?;
    Ok(other.is_some())
}

pub(crate) async fn prepare(
    db: &Db,
    id: Option<i64>,
    fields: &Map<String, Value>,
) -> Result<Option<Prepared>, DbError> {
    let adding = id.is_none();
    let mut errors = Vec::new();
    let own_iblock = match id {
        Some(id) => {
            let row: Option<i64> =
                sqlx::query_scalar("SELECT iblock_id FROM elements WHERE id = ?1")
                    .bind(id)
                    .fetch_optional(db.read())
                    .await?;
            match row {
                Some(iblock) => Some(iblock),
                None => return Ok(None),
            }
        }
        None => None,
    };
    // 1. Infoblock: on add without IBLOCK_ID the message is repeated twice.
    let passed = fields.get("IBLOCK_ID");
    let mut iblock = None;
    match (passed.and_then(input::int), own_iblock) {
        (Some(wanted), own) => match load_iblock(db, wanted).await? {
            Some(found) if own.is_none_or(|o| o == wanted) => iblock = Some((wanted, found)),
            Some(_) | None => errors.push(BAD_IBLOCK.to_owned()),
        },
        (None, Some(own)) if passed.is_none() => {
            iblock = load_iblock(db, own).await?.map(|b| (own, b));
        }
        (None, _) if passed.is_none() && adding => {
            errors.extend([BAD_IBLOCK.to_owned(), BAD_IBLOCK.to_owned()]);
        }
        (None, _) => errors.push(BAD_IBLOCK.to_owned()),
    }
    // Updating an element of its own infoblock is still possible.
    if iblock.is_none() {
        if let Some(own) = own_iblock {
            iblock = load_iblock(db, own).await?.map(|b| (own, b));
        }
    }
    // 2. Name.
    let name = fields.get("NAME");
    if (adding && name.is_none_or(is_empty)) || (!adding && name.is_some_and(is_empty)) {
        errors.push("The name is not entered.".into());
    }
    // 3–4. Activity dates.
    if bad_date(fields, &["ACTIVE_FROM", "DATE_ACTIVE_FROM"]) {
        errors.push("Invalid format of the active-from date.".into());
    }
    if bad_date(fields, &["ACTIVE_TO", "DATE_ACTIVE_TO"]) {
        errors.push("Invalid format of the active-to date.".into());
    }
    let header: Option<&IblockHeader> = iblock.as_ref().and_then(|(_, b)| b.header.as_ref());
    // 5. Symbolic code uniqueness, only if enabled in the settings.
    if let (Some((iblock_id, _)), Some(h)) = (&iblock, header) {
        let code = fields.get("CODE").map(text).unwrap_or_default();
        if h.code_unique && !code.is_empty() && code_taken(db, *iblock_id, &code, id).await? {
            errors.push("An element with this symbolic code already exists.".into());
        }
    }
    // 6. Required fields: on add, empty or not passed; on update, passed empty.
    for code in header
        .map(|h| h.required_fields.as_slice())
        .unwrap_or_default()
    {
        let value = get(fields, &aliases(code));
        let missing = match value {
            None => adding,
            Some(v) => is_empty(v) || (code == "IBLOCK_SECTION" && input::int(v) == Some(0)),
        };
        if missing {
            errors.push(format!(
                "Required field \"{}\" is not filled in.",
                field_name(code)
            ));
        }
    }
    // 7. Required properties, only among those passed.
    if let (Some((_, b)), Some(Value::Object(values))) = (&iblock, fields.get("PROPERTY_VALUES")) {
        for (prop, value) in input::props(b.props(), values) {
            if prop.required && value.is_none() {
                errors.push(format!(
                    "Required property \"{}\" is not filled in.",
                    prop.name
                ));
            }
        }
    }
    Ok(Some(Prepared {
        id,
        iblock_id: iblock.as_ref().map(|(id, _)| *id),
        iblock: iblock.map(|(_, b)| b.code),
        errors,
    }))
}
