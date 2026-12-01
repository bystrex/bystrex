//! Linked records in selection form: sections
//! of the `SECTION.PATH` path, `LINK_ELEMENT_VALUE` and `LINK_SECTION_VALUE`. Every
//! key has a `~` pair; addresses use standard escaping.

use bystrex_core::compat::text::{escape_ex, escape_seo, escape_std};
use bystrex_db::elements::ElementRow;
use bystrex_db::sections::SectionRow;
use bystrex_db::DbError;
use serde_json::{json, Map, Value};

use super::loader::Loader;
use super::php_map;
use super::urls::{replace, UrlTemplates};

/// Section fields in the `news.list` path.
pub const LIST_PATH: &[&str] = &[
    "ID",
    "IBLOCK_ID",
    "NAME",
    "SECTION_PAGE_URL",
    "CODE",
    "EXTERNAL_ID",
    "IBLOCK_TYPE_ID",
    "IBLOCK_CODE",
    "IBLOCK_EXTERNAL_ID",
    "GLOBAL_ACTIVE",
    "IBLOCK_SECTION_ID",
];

/// Section fields in the `news.detail` path.
pub const DETAIL_PATH: &[&str] = &[
    "ID",
    "CODE",
    "XML_ID",
    "EXTERNAL_ID",
    "IBLOCK_ID",
    "IBLOCK_SECTION_ID",
    "SORT",
    "NAME",
    "ACTIVE",
    "DEPTH_LEVEL",
    "SECTION_PAGE_URL",
    "IBLOCK_TYPE_ID",
    "IBLOCK_CODE",
    "IBLOCK_EXTERNAL_ID",
    "GLOBAL_ACTIVE",
];

/// Section fields in `LINK_SECTION_VALUE`.
const LINK_SECTION: &[&str] = &[
    "ID",
    "IBLOCK_ID",
    "NAME",
    "SECTION_PAGE_URL",
    "PICTURE",
    "DETAIL_PICTURE",
    "SORT",
    "CODE",
    "EXTERNAL_ID",
    "IBLOCK_TYPE_ID",
    "IBLOCK_CODE",
    "IBLOCK_EXTERNAL_ID",
    "GLOBAL_ACTIVE",
];

/// Address keys: `KEY` is escaped in the standard way.
const URLS: &[&str] = &[
    "DETAIL_PAGE_URL",
    "SECTION_PAGE_URL",
    "LIST_PAGE_URL",
    "CANONICAL_PAGE_URL",
];

fn text(value: Option<&str>) -> Value {
    value
        .filter(|v| !v.is_empty())
        .map_or(Value::Null, |v| json!(v))
}

fn id(value: Option<i64>) -> Value {
    value.map_or(Value::Null, |v| json!(v.to_string()))
}

fn yn(flag: bool) -> Value {
    json!(if flag { "Y" } else { "N" })
}

/// The escaped `KEY` value for the original `~KEY`.
fn escaped(key: &str, raw: &Value) -> Value {
    match raw.as_str() {
        Some(s) if URLS.contains(&key) => json!(escape_std(s)),
        Some(s) => json!(escape_ex(s)),
        None => raw.clone(),
    }
}

/// `KEY`/`~KEY` pairs for keys `keys` from the original values.
fn pick(raw: &Map<String, Value>, keys: &[&str]) -> Map<String, Value> {
    let mut out = Map::new();
    for key in keys {
        let value = raw.get(*key).cloned().unwrap_or(Value::Null);
        out.insert((*key).to_owned(), escaped(key, &value));
        out.insert(format!("~{key}"), value);
    }
    out
}

/// `KEY` of the result row addresses: standard escaping.
pub fn std_urls(row: &mut Map<String, Value>) {
    for key in URLS {
        if let Some(raw) = row.get(&format!("~{key}")).and_then(Value::as_str) {
            let value = json!(escape_std(raw));
            row.insert((*key).to_owned(), value);
        }
    }
}

/// The section's original values.
async fn section_raw(
    loader: &mut Loader<'_>,
    s: &SectionRow,
) -> Result<Map<String, Value>, DbError> {
    let chain = loader.chain(s.id).await?;
    let depth = chain.len().max(1);
    let global = chain.iter().all(|c| c.active) && s.active;
    let a = loader.addr(s.iblock_id);
    let raw = json!({
        "ID": s.id.to_string(),
        "CODE": text(Some(&s.code)),
        "XML_ID": text(s.xml_id.as_deref()),
        "EXTERNAL_ID": text(s.xml_id.as_deref()),
        "IBLOCK_ID": s.iblock_id.to_string(),
        "IBLOCK_SECTION_ID": id(s.parent_id),
        "SORT": s.sort.to_string(),
        "NAME": s.name,
        "ACTIVE": yn(s.active),
        "DEPTH_LEVEL": depth.to_string(),
        "SECTION_PAGE_URL": text(s.url.as_deref()),
        "PICTURE": null,
        "DETAIL_PICTURE": null,
        "IBLOCK_TYPE_ID": text(Some(&a.type_id)),
        "IBLOCK_CODE": text(Some(&a.code)),
        "IBLOCK_EXTERNAL_ID": text(a.xml_id.as_deref()),
        "GLOBAL_ACTIVE": yn(global),
    });
    Ok(match raw {
        Value::Object(map) => map,
        _ => Map::new(),
    })
}

/// Section SEO: saved values, escaped without double encoding.
pub fn section_seo(s: &SectionRow) -> Value {
    let mut out = Map::new();
    for (key, value) in [
        ("SECTION_META_TITLE", &s.seo_title),
        ("SECTION_META_KEYWORDS", &s.seo_keywords),
        ("SECTION_META_DESCRIPTION", &s.seo_description),
        ("SECTION_PAGE_TITLE", &s.seo_h1),
    ] {
        if let Some(value) = value.as_deref().filter(|v| !v.is_empty()) {
            out.insert(key.into(), json!(escape_seo(value)));
        }
    }
    php_map(out)
}

/// The path of section `id` for `SECTION.PATH` with fields `keys`; addresses follow
/// the call's `SECTION_URL` template, if given.
pub async fn path(
    loader: &mut Loader<'_>,
    id: i64,
    keys: &[&str],
    urls: &UrlTemplates,
) -> Result<Vec<Value>, DbError> {
    let chain = loader.chain(id).await?.to_vec();
    let mut out = Vec::new();
    for s in &chain {
        let mut entry = pick(&section_raw(loader, s).await?, keys);
        let url = urls.section(loader, s).await?;
        replace(&mut entry, "SECTION_PAGE_URL", url);
        entry.insert("IPROPERTY_VALUES".into(), section_seo(s));
        out.push(Value::Object(entry));
    }
    Ok(out)
}

/// A `LINK_SECTION_VALUE` record.
pub async fn link_section(loader: &mut Loader<'_>, s: &SectionRow) -> Result<Value, DbError> {
    Ok(Value::Object(pick(
        &section_raw(loader, s).await?,
        LINK_SECTION,
    )))
}

/// A `LINK_ELEMENT_VALUE` record.
pub fn link_element(loader: &Loader<'_>, el: &ElementRow) -> Value {
    let a = loader.addr(el.iblock_id);
    let raw = json!({
        "ID": el.id.to_string(),
        "IBLOCK_ID": el.iblock_id.to_string(),
        "NAME": el.name,
        "DETAIL_PAGE_URL": text(el.url.as_deref()),
        "PREVIEW_PICTURE": id(el.preview_picture),
        "DETAIL_PICTURE": id(el.detail_picture),
        "SORT": el.sort.to_string(),
        "LANG_DIR": a.lang_dir,
        "CODE": text(Some(&el.code)),
        "EXTERNAL_ID": text(el.xml_id.as_deref()),
        "IBLOCK_SECTION_ID": id(el.section_id),
        "IBLOCK_TYPE_ID": text(Some(&a.type_id)),
        "IBLOCK_CODE": text(Some(&a.code)),
        "IBLOCK_EXTERNAL_ID": text(a.xml_id.as_deref()),
        "LID": a.lid,
    });
    match raw {
        Value::Object(map) => {
            let keys: Vec<String> = map.keys().cloned().collect();
            let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
            Value::Object(pick(&map, &keys))
        }
        _ => Value::Null,
    }
}
