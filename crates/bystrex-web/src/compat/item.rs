//! An element in `arResult`: the result row with
//! `~` pairs and computed keys without pairs: images, `FIELDS`,
//! `DISPLAY_ACTIVE_FROM`, `PROPERTIES`, `DISPLAY_PROPERTIES`, `IPROPERTY_VALUES`.

use bystrex_core::compat::dates::DateTime;
use bystrex_core::compat::text::escape_seo;
use bystrex_core::schema::IblockSchema;
use bystrex_core::seo::{SeoData, SeoEntity};
use bystrex_db::elements::ElementRow;
use bystrex_db::DbError;
use serde_json::{json, Map, Value};

use super::display::display;
use super::file::picture;
use super::loader::Loader;
use super::php_map;
use super::props::{property, Values};
use super::records::std_urls;
use crate::edit_area::ELEMENT_FORM;
use crate::view::{iblock_entity, section_entity, seo_template};

/// What to output for an element.
pub struct Shape<'a> {
    pub schema: &'a IblockSchema,
    pub iblock_id: i64,
    pub field_code: &'a [String],
    pub property_code: &'a [String],
    pub date_format: &'a str,
    /// The ready list address: the selection returns `LIST_PAGE_URL` as a mask.
    pub list_url: &'a str,
    /// `PROPERTIES` with all properties: for a list only with a non-empty
    /// `PROPERTY_CODE`, for a detail page also with meta tag sources.
    pub properties: bool,
    /// A detail page (`news.detail`): no edit links, `PROPERTIES` is always present,
    /// properties also have `TIMESTAMP_X` and `TMP_ID`.
    pub detail: bool,
}

/// Element SEO values, escaped.
async fn iproperty(
    loader: &mut Loader<'_>,
    schema: &IblockSchema,
    el: &ElementRow,
) -> Result<Map<String, Value>, DbError> {
    let props = el.props_map();
    let parent = match el.section_id {
        Some(id) => loader.section(id).await?.cloned(),
        None => None,
    };
    let data = SeoData {
        this: SeoEntity {
            name: &el.name,
            code: &el.code,
            preview_text: el.preview_text.as_deref().unwrap_or(""),
            detail_text: el.detail_text.as_deref().unwrap_or(""),
        },
        parent: parent.as_ref().map(section_entity),
        iblock: iblock_entity(&schema.header),
        sections: parent.iter().map(|s| s.name.as_str()).collect(),
        props: Some(&props),
    };
    let header = &schema.header;
    let title = el
        .seo_title
        .clone()
        .or_else(|| seo_template(header.seo_element_title.as_ref(), &data));
    let description = el
        .seo_description
        .clone()
        .or_else(|| seo_template(header.seo_element_description.as_ref(), &data));
    let mut out = Map::new();
    for (key, value) in [
        ("ELEMENT_META_TITLE", title),
        ("ELEMENT_META_KEYWORDS", el.seo_keywords.clone()),
        ("ELEMENT_META_DESCRIPTION", description),
        ("ELEMENT_PAGE_TITLE", el.seo_h1.clone()),
    ] {
        if let Some(value) = value.filter(|v| !v.is_empty()) {
            out.insert(key.into(), json!(escape_seo(&value)));
        }
    }
    Ok(out)
}

/// An element image: the file array instead of an ID. `ALT`/`TITLE` come from SEO,
/// otherwise `NAME`; the fallback name is not written to `IPROPERTY_VALUES`.
async fn set_picture(
    loader: &mut Loader<'_>,
    item: &mut Map<String, Value>,
    seo: &Map<String, Value>,
    key: &str,
    id: Option<i64>,
) -> Result<(), DbError> {
    let name = item.get("NAME").and_then(Value::as_str).unwrap_or_default();
    let text = |suffix: &str| {
        seo.get(&format!("ELEMENT_{key}_FILE_{suffix}"))
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
            .unwrap_or(name)
            .to_owned()
    };
    let (alt, title) = (text("ALT"), text("TITLE"));
    let file = loader.file_id(id).await?;
    item.insert(key.into(), picture(file, &alt, &title));
    Ok(())
}

/// "Edit" and "Delete" links for the edit panel.
fn edit_links(item: &mut Map<String, Value>, schema: &IblockSchema, el: &ElementRow) {
    let kind = schema.header.type_id.as_deref().unwrap_or(schema.code());
    let query = format!(
        "IBLOCK_ID={}&type={kind}&ID={}&lang=ru",
        el.iblock_id, el.id
    );
    item.insert(
        "EDIT_LINK".into(),
        json!(format!("{ELEMENT_FORM}?{query}&bxpublic=Y")),
    );
    item.insert(
        "DELETE_LINK".into(),
        json!(format!("{ELEMENT_FORM}?{query}&action=delete")),
    );
}

/// Builds an element from the "for template" result row and the element record.
pub async fn build(
    loader: &mut Loader<'_>,
    shape: &Shape<'_>,
    mut item: Map<String, Value>,
    el: &ElementRow,
) -> Result<Map<String, Value>, DbError> {
    // In the component's selection an empty text is an empty string.
    for key in [
        "PREVIEW_TEXT",
        "DETAIL_TEXT",
        "~PREVIEW_TEXT",
        "~DETAIL_TEXT",
    ] {
        if item.get(key).is_some_and(Value::is_null) {
            item.insert(key.into(), json!(""));
        }
    }
    if item.contains_key("LIST_PAGE_URL") {
        item.insert("~LIST_PAGE_URL".into(), json!(shape.list_url));
    }
    std_urls(&mut item);
    let seo = iproperty(loader, shape.schema, el).await?;
    if item.contains_key("PREVIEW_PICTURE") {
        set_picture(
            loader,
            &mut item,
            &seo,
            "PREVIEW_PICTURE",
            el.preview_picture,
        )
        .await?;
    }
    if item.contains_key("DETAIL_PICTURE") {
        set_picture(loader, &mut item, &seo, "DETAIL_PICTURE", el.detail_picture).await?;
    }
    if !shape.detail {
        edit_links(&mut item, shape.schema, el);
    }
    let shown = el
        .active_from
        .as_deref()
        .and_then(DateTime::parse)
        .map(|d| d.format(shape.date_format))
        .unwrap_or_default();
    item.insert("DISPLAY_ACTIVE_FROM".into(), json!(shown));
    // Only `FIELD_CODE` codes present in the row; values are `KEY`.
    let mut fields = Map::new();
    for code in shape.field_code {
        if let Some(value) = item.get(code) {
            fields.insert(code.clone(), value.clone());
        }
    }
    if shape.detail {
        item.insert("IPROPERTY_VALUES".into(), php_map(seo.clone()));
    }
    item.insert("FIELDS".into(), Value::Object(fields));
    if shape.properties {
        let (all, shown) = properties(loader, shape, el).await?;
        item.insert("PROPERTIES".into(), php_map(all));
        item.insert("DISPLAY_PROPERTIES".into(), php_map(shown));
    } else {
        if shape.detail {
            item.insert("PROPERTIES".into(), json!([]));
        }
        item.insert("DISPLAY_PROPERTIES".into(), json!([]));
    }
    if !shape.detail {
        item.insert("IPROPERTY_VALUES".into(), php_map(seo));
    }
    Ok(item)
}

/// `PROPERTIES` (all properties) and `DISPLAY_PROPERTIES` (selected non-empty ones).
pub async fn properties(
    loader: &mut Loader<'_>,
    shape: &Shape<'_>,
    el: &ElementRow,
) -> Result<(Map<String, Value>, Map<String, Value>), DbError> {
    let stored = el.props_map();
    let mut all = Map::new();
    let mut values = Vec::new();
    for (index, prop) in shape.schema.properties.iter().enumerate() {
        let v = Values::read(prop, stored.get(&prop.code));
        let m = property(prop, index, shape.iblock_id, el.id, &v, shape.detail);
        all.insert(prop.code.clone(), Value::Object(m));
        values.push(v);
    }
    let mut shown = Map::new();
    for code in shape.property_code {
        let Some(index) = shape.schema.properties.iter().position(|p| p.code == *code) else {
            // A nonexistent code is a key with a `null` value.
            all.entry(code.clone()).or_insert(Value::Null);
            continue;
        };
        let (prop, v) = (&shape.schema.properties[index], &values[index]);
        if v.is_empty() {
            continue;
        }
        let Some(Value::Object(m)) = all.get(&prop.code).cloned() else {
            continue;
        };
        let m = display(loader, prop, v, m).await?;
        shown.insert(prop.code.clone(), Value::Object(m));
    }
    Ok((all, shown))
}
