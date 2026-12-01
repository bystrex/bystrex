//! Element fields in a result row: all values are strings,
//! empty ones are `null`, dates are in the site format.

use serde_json::Value;

use super::fields::searchable;
use super::model::{Ctx, Element};
use super::value::{format_day, format_iso, format_site, stored_date};

/// The full set of fields: `select` is empty or not passed.
pub(crate) const FULL: &[&str] = &[
    "SORT",
    "ID",
    "TIMESTAMP_X",
    "TIMESTAMP_X_UNIX",
    "MODIFIED_BY",
    "DATE_CREATE",
    "DATE_CREATE_UNIX",
    "CREATED_BY",
    "IBLOCK_ID",
    "IBLOCK_SECTION_ID",
    "ACTIVE",
    "ACTIVE_FROM_X",
    "ACTIVE_FROM",
    "ACTIVE_TO",
    "DATE_ACTIVE_FROM",
    "DATE_ACTIVE_TO",
    "NAME",
    "PREVIEW_PICTURE",
    "PREVIEW_TEXT",
    "PREVIEW_TEXT_TYPE",
    "DETAIL_PICTURE",
    "DETAIL_TEXT",
    "DETAIL_TEXT_TYPE",
    "SEARCHABLE_CONTENT",
    "WF_STATUS_ID",
    "WF_PARENT_ELEMENT_ID",
    "WF_LAST_HISTORY_ID",
    "WF_NEW",
    "LOCK_STATUS",
    "WF_LOCKED_BY",
    "WF_DATE_LOCK",
    "WF_COMMENTS",
    "IN_SECTIONS",
    "SHOW_COUNTER",
    "SHOW_COUNTER_START",
    "SHOW_COUNTER_START_X",
    "CODE",
    "TAGS",
    "XML_ID",
    "EXTERNAL_ID",
    "TMP_ID",
    "USER_NAME",
    "LOCKED_USER_NAME",
    "CREATED_USER_NAME",
    "LANG_DIR",
    "LID",
    "IBLOCK_TYPE_ID",
    "IBLOCK_CODE",
    "IBLOCK_NAME",
    "IBLOCK_EXTERNAL_ID",
    "DETAIL_PAGE_URL",
    "LIST_PAGE_URL",
    "CANONICAL_PAGE_URL",
    "CREATED_DATE",
    "BP_PUBLISHED",
];

fn s(text: impl Into<String>) -> Value {
    Value::String(text.into())
}

fn opt(text: Option<&str>) -> Value {
    text.filter(|t| !t.is_empty()).map_or(Value::Null, s)
}

fn date(text: Option<&str>, format: fn(i64) -> String) -> Value {
    text.and_then(stored_date)
        .map_or(Value::Null, |at| s(format(at)))
}

/// Text type: the one set on write (`text`/`html`), otherwise by content:
/// non-empty text is stored in Bystrex as HTML, empty text is `text`.
fn text_type(kind: Option<&str>, text: Option<&str>) -> Value {
    match kind {
        Some(k @ ("text" | "html")) => s(k),
        _ if text.is_some_and(|t| !t.is_empty()) => s("html"),
        _ => s("text"),
    }
}

fn file_id(id: Option<i64>) -> Value {
    id.map_or(Value::Null, |id| s(id.to_string()))
}

/// Field value from the full set; `None` means there is no such field.
/// `resolved` is a row "for the template": the page address is already built.
pub(crate) fn field(ctx: &Ctx, el: &Element, name: &str, resolved: bool) -> Option<Value> {
    let i = &el.item;
    let iblock = ctx.iblocks.get(&i.iblock_id);
    let header = iblock.and_then(|b| b.header.as_ref());
    let unix = |text: Option<&str>| {
        text.and_then(stored_date)
            .map_or(Value::Null, |t| s(t.to_string()))
    };
    Some(match name {
        "SORT" => s(i.sort.to_string()),
        "ID" => s(i.id.to_string()),
        "TIMESTAMP_X" => date(i.updated_at.as_deref(), format_site),
        "TIMESTAMP_X_UNIX" => unix(i.updated_at.as_deref()),
        "DATE_CREATE" => date(i.created_at.as_deref(), format_site),
        "DATE_CREATE_UNIX" => unix(i.created_at.as_deref()),
        "CREATED_DATE" => date(i.created_at.as_deref(), format_day),
        "MODIFIED_BY" | "CREATED_BY" => s("0"),
        "IBLOCK_ID" => s(i.iblock_id.to_string()),
        "IBLOCK_SECTION_ID" => i.section_id.map_or(Value::Null, |id| s(id.to_string())),
        "ACTIVE" => s(if i.active { "Y" } else { "N" }),
        "ACTIVE_FROM_X" => date(i.active_from.as_deref(), format_iso),
        "ACTIVE_FROM" | "DATE_ACTIVE_FROM" => date(i.active_from.as_deref(), format_site),
        "ACTIVE_TO" | "DATE_ACTIVE_TO" => date(i.active_to.as_deref(), format_site),
        "NAME" => s(i.name.clone()),
        "PREVIEW_TEXT" => opt(i.preview_text.as_deref()),
        "PREVIEW_TEXT_TYPE" => text_type(i.preview_text_type.as_deref(), i.preview_text.as_deref()),
        "DETAIL_TEXT" => opt(i.detail_text.as_deref()),
        "DETAIL_TEXT_TYPE" => text_type(i.detail_text_type.as_deref(), i.detail_text.as_deref()),
        "PREVIEW_PICTURE" => file_id(i.preview_picture),
        "DETAIL_PICTURE" => file_id(i.detail_picture),
        "SEARCHABLE_CONTENT" => s(searchable(el)),
        "WF_STATUS_ID" => s("1"),
        "LOCK_STATUS" => s("green"),
        "IN_SECTIONS" => s(if el.sections.is_empty() { "N" } else { "Y" }),
        "CODE" => opt(Some(&i.code)),
        "XML_ID" | "EXTERNAL_ID" => opt(i.xml_id.as_deref()),
        "LANG_DIR" => s("/"),
        "LID" => s("s1"),
        "IBLOCK_TYPE_ID" => opt(header.and_then(|h| h.type_id.as_deref())),
        "IBLOCK_CODE" => opt(iblock.map(|b| b.code.as_str())),
        "IBLOCK_NAME" => opt(iblock.map(|b| b.name.as_str())),
        "IBLOCK_EXTERNAL_ID" => opt(header.and_then(|h| h.xml_id.as_deref())),
        "DETAIL_PAGE_URL" if resolved => opt(i.url.as_deref()),
        "DETAIL_PAGE_URL" => opt(header.and_then(|h| h.url_element.as_deref())),
        "LIST_PAGE_URL" => opt(header.and_then(|h| h.url_list.as_deref())),
        "BP_PUBLISHED" => s("Y"),
        "TAGS" => opt(i.tags.as_deref()),
        "WF_PARENT_ELEMENT_ID"
        | "WF_LAST_HISTORY_ID"
        | "WF_NEW"
        | "WF_LOCKED_BY"
        | "WF_DATE_LOCK"
        | "WF_COMMENTS"
        | "SHOW_COUNTER"
        | "SHOW_COUNTER_START"
        | "SHOW_COUNTER_START_X"
        | "TMP_ID"
        | "USER_NAME"
        | "LOCKED_USER_NAME"
        | "CREATED_USER_NAME"
        | "CANONICAL_PAGE_URL" => Value::Null,
        _ => return None,
    })
}
