//! `DISPLAY_PROPERTIES`: selected non-empty properties with
//! ready value HTML in `DISPLAY_VALUE`.

use bystrex_core::compat::text::{escape_ex, escape_std, text_to_html};
use bystrex_core::schema::{PropertySchema, PropertyType};
use bystrex_db::DbError;
use serde_json::{json, Map, Value};

use super::file::{file_array, FileRef};
use super::loader::Loader;
use super::props::Values;
use super::records::{link_element, link_section};

/// An empty set of linked records is `false`.
fn or_false(map: Map<String, Value>) -> Value {
    if map.is_empty() {
        Value::Bool(false)
    } else {
        Value::Object(map)
    }
}

fn link(href: &str, text: &str) -> String {
    format!("<a href=\"{}\">{text}</a>", escape_std(href))
}

/// A string or number: `http…` and `www…` addresses become links.
fn scalar(text: &str) -> String {
    let shown = escape_ex(text);
    if text.starts_with("http") {
        link(text, &shown)
    } else if text.starts_with("www") {
        link(&format!("https://{text}"), &shown)
    } else {
        shown
    }
}

fn html(value: &Value) -> String {
    let text = value["TEXT"].as_str().unwrap_or_default();
    if value["TYPE"].as_str() == Some("TEXT") {
        text_to_html(text)
    } else {
        text.to_owned()
    }
}

/// One value is a string, two or more are a list, none is `false`.
fn collapse(mut items: Vec<Value>) -> Value {
    match items.len() {
        0 => Value::Bool(false),
        1 => items.pop().unwrap_or(Value::Bool(false)),
        _ => Value::Array(items),
    }
}

/// Adds `DISPLAY_VALUE` and linked records to the property array.
pub async fn display(
    loader: &mut Loader<'_>,
    prop: &PropertySchema,
    values: &Values,
    mut m: Map<String, Value>,
) -> Result<Map<String, Value>, DbError> {
    let mut shown = Vec::new();
    match prop.kind {
        PropertyType::File => {
            let mut files = Vec::new();
            for raw in &values.raw {
                let Some(file) = FileRef::parse(raw) else {
                    continue;
                };
                if let Some(item) = loader.file(&file).await? {
                    let array = file_array(item);
                    shown.push(json!(link(&item.url(), "Загрузить")));
                    files.push(Value::Object(array));
                }
            }
            m.insert("FILE_VALUE".into(), collapse(files));
        }
        PropertyType::Element => {
            let mut linked = Map::new();
            for id in values.raw.iter().filter_map(id_of) {
                let Some(row) = loader.element(id).await?.cloned() else {
                    continue;
                };
                let url = row.url.clone().unwrap_or_default();
                shown.push(json!(link(&url, &escape_ex(&row.name))));
                linked.insert(row.id.to_string(), link_element(loader, &row));
            }
            m.insert("LINK_ELEMENT_VALUE".into(), or_false(linked));
        }
        PropertyType::Section => {
            let mut linked = Map::new();
            for id in values.raw.iter().filter_map(id_of) {
                let Some(row) = loader.section(id).await?.cloned() else {
                    continue;
                };
                let url = row.url.clone().unwrap_or_default();
                shown.push(json!(link(&url, &escape_ex(&row.name))));
                linked.insert(row.id.to_string(), link_section(loader, &row).await?);
            }
            m.insert("LINK_SECTION_VALUE".into(), or_false(linked));
        }
        PropertyType::Bool => {
            for text in &values.text {
                let yes = text.as_str() == Some("Y");
                shown.push(json!(if yes { "Yes" } else { "No" }));
            }
        }
        PropertyType::Reference => {
            // The property stores the record's external code; its name is shown.
            let reference = prop.reference.as_deref().unwrap_or_default();
            for text in &values.text {
                let code = text.as_str().unwrap_or_default();
                let name = match loader.reference_item(reference, code).await? {
                    Some(item) => item.name.clone(),
                    None => code.to_owned(),
                };
                shown.push(json!(escape_ex(&name)));
            }
        }
        PropertyType::Html => shown.extend(values.text.iter().map(|v| json!(html(v)))),
        PropertyType::Enum => {
            shown.extend(
                values
                    .text
                    .iter()
                    .map(|v| json!(escape_ex(v.as_str().unwrap_or_default()))),
            );
        }
        _ => shown.extend(
            values
                .text
                .iter()
                .map(|v| json!(scalar(v.as_str().unwrap_or_default()))),
        ),
    }
    m.insert("DISPLAY_VALUE".into(), collapse(shown));
    Ok(m)
}

fn id_of(raw: &Value) -> Option<i64> {
    match raw {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}
