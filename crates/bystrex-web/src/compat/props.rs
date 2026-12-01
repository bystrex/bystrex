//! Element `PROPERTIES`: property metadata and
//! the value in the previous system's form.

use bystrex_core::compat::dates;
use bystrex_core::schema::{PropertySchema, PropertyType};
use serde_json::{json, Map, Value};

use super::{escape_deep, put};

/// A property value in the Bystrex database → strings of the previous system.
pub struct Values {
    /// Original values without empty ones.
    pub raw: Vec<Value>,
    /// Values as strings (`~VALUE`); for HTML, a `{TEXT, TYPE}` object.
    pub text: Vec<Value>,
}

/// The property code in the selection: the type letter and the user type.
pub fn kind_code(kind: PropertyType) -> (&'static str, Option<&'static str>) {
    match kind {
        PropertyType::String | PropertyType::Text | PropertyType::Bool => ("S", None),
        PropertyType::Html => ("S", Some("HTML")),
        PropertyType::Date => ("S", Some("DateTime")),
        PropertyType::Reference => ("S", Some("directory")),
        PropertyType::Number => ("N", None),
        PropertyType::Enum => ("L", None),
        PropertyType::File => ("F", None),
        PropertyType::Element => ("E", None),
        PropertyType::Section => ("G", None),
    }
}

fn yn(flag: bool) -> &'static str {
    if flag {
        "Y"
    } else {
        "N"
    }
}

/// A number without trailing zeros: `10.50` → `10.5`, `10.0` → `10`.
pub fn number_text(raw: &Value) -> String {
    let parsed = match raw {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().replace(',', ".").parse::<f64>().ok(),
        _ => None,
    };
    match parsed {
        Some(n) if n.is_finite() => format!("{n}"),
        _ => plain(raw),
    }
}

fn plain(raw: &Value) -> String {
    match raw {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// List option text: the value is stored as text or as the option ID.
fn enum_text(prop: &PropertySchema, raw: &Value) -> String {
    if let Some(id) = raw.as_i64() {
        if let Some((text, _)) = prop.value_ids.iter().find(|(_, v)| **v == id) {
            return text.clone();
        }
    }
    plain(raw)
}

fn html_value(raw: &Value) -> Value {
    match raw {
        Value::Object(map) => {
            let text = map.get("TEXT").map(plain).unwrap_or_default();
            let kind = map.get("TYPE").map(plain).unwrap_or_default();
            let kind = if kind.eq_ignore_ascii_case("text") {
                "TEXT"
            } else {
                "HTML"
            };
            json!({ "TEXT": text, "TYPE": kind })
        }
        other => json!({ "TEXT": plain(other), "TYPE": "HTML" }),
    }
}

impl Values {
    pub fn read(prop: &PropertySchema, stored: Option<&Value>) -> Self {
        let list: Vec<Value> = match stored {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(items)) => items.clone(),
            Some(one) => vec![one.clone()],
        };
        let raw: Vec<Value> = list
            .into_iter()
            .filter(|v| !matches!(v, Value::Null) && v.as_str() != Some(""))
            .collect();
        let text = raw
            .iter()
            .map(|v| match prop.kind {
                PropertyType::Number => Value::String(number_text(v)),
                PropertyType::Enum => Value::String(enum_text(prop, v)),
                PropertyType::Bool => Value::String(
                    yn(v.as_bool().unwrap_or_else(|| {
                        !matches!(plain(v).as_str(), "" | "0" | "N" | "n" | "false")
                    }))
                    .into(),
                ),
                PropertyType::Date => {
                    let text = plain(v);
                    Value::String(dates::full(Some(&text)).unwrap_or(text))
                }
                PropertyType::Html => html_value(v),
                _ => Value::String(plain(v)),
            })
            .collect();
        Self { raw, text }
    }

    pub fn is_empty(&self) -> bool {
        self.raw.is_empty()
    }
}

/// Property metadata. `index` is the position in the schema, from zero; `detail` is a selection
/// of one element (`news.detail`): it also has `TIMESTAMP_X` and `TMP_ID`.
pub fn meta(
    prop: &PropertySchema,
    index: usize,
    iblock_id: i64,
    detail: bool,
) -> Map<String, Value> {
    let (kind, user_type) = kind_code(prop.kind);
    let id = prop
        .legacy_id
        .unwrap_or_else(|| i64::try_from(index).unwrap_or(0) + 1);
    let link = match prop.kind {
        PropertyType::Element | PropertyType::Section => iblock_id,
        _ => 0,
    };
    let settings = match prop.kind {
        PropertyType::Reference => json!({
            "size": 1, "width": 0, "group": "N", "multiple": "N",
            "TABLE_NAME": prop.reference.clone().unwrap_or_default(),
        }),
        _ => Value::Null,
    };
    let mut m = Map::new();
    m.insert("ID".into(), json!(id.to_string()));
    m.insert("IBLOCK_ID".into(), json!(iblock_id.to_string()));
    if detail {
        m.insert("TIMESTAMP_X".into(), Value::Null);
    }
    put(&mut m, "NAME", json!(prop.name));
    m.insert("ACTIVE".into(), json!("Y"));
    m.insert("SORT".into(), json!(((index + 1) * 100).to_string()));
    m.insert("CODE".into(), json!(prop.code));
    put(&mut m, "DEFAULT_VALUE", json!(""));
    m.insert("PROPERTY_TYPE".into(), json!(kind));
    let rows = if prop.kind == PropertyType::Text {
        "3"
    } else {
        "1"
    };
    m.insert("ROW_COUNT".into(), json!(rows));
    m.insert("COL_COUNT".into(), json!("30"));
    m.insert("LIST_TYPE".into(), json!("L"));
    m.insert("MULTIPLE".into(), json!(yn(prop.multiple)));
    m.insert("XML_ID".into(), Value::Null);
    m.insert("FILE_TYPE".into(), json!(""));
    m.insert("MULTIPLE_CNT".into(), json!("5"));
    if detail {
        m.insert("TMP_ID".into(), Value::Null);
    }
    m.insert("LINK_IBLOCK_ID".into(), json!(link.to_string()));
    m.insert("WITH_DESCRIPTION".into(), json!("N"));
    m.insert("SEARCHABLE".into(), json!("N"));
    m.insert("FILTRABLE".into(), json!(yn(prop.filterable)));
    m.insert("IS_REQUIRED".into(), json!(yn(prop.required)));
    m.insert("VERSION".into(), json!("1"));
    m.insert("USER_TYPE".into(), json!(user_type));
    m.insert("USER_TYPE_SETTINGS".into(), settings);
    m.insert("HINT".into(), json!(""));
    m
}

/// One or a list: a single property gives the value or `single_empty`,
/// a multiple one gives a list or `false`.
fn shape(prop: &PropertySchema, items: Vec<Value>, single_empty: Value) -> Value {
    if prop.multiple {
        if items.is_empty() {
            Value::Bool(false)
        } else {
            Value::Array(items)
        }
    } else {
        items.into_iter().next().unwrap_or(single_empty)
    }
}

/// The whole property: metadata and value. `element_id` provides the service
/// `PROPERTY_VALUE_ID`: Bystrex values have no numbers of their own.
pub fn property(
    prop: &PropertySchema,
    index: usize,
    iblock_id: i64,
    element_id: i64,
    values: &Values,
    detail: bool,
) -> Map<String, Value> {
    let mut m = meta(prop, index, iblock_id, detail);
    let ids = (0..values.text.len())
        .map(|n| json!(format!("{element_id}:{}:{n}", prop.code)))
        .collect();
    m.insert("PROPERTY_VALUE_ID".into(), shape(prop, ids, Value::Null));
    let raw = shape(prop, values.text.clone(), json!(""));
    m.insert("VALUE".into(), escape_deep(&raw));
    m.insert("~VALUE".into(), raw);
    // Description: `null` for a single value (Bystrex stores no descriptions),
    // `""` for an empty one; for a multiple one, a `""` per value.
    let description = match (prop.multiple, values.is_empty()) {
        (true, _) => shape(prop, vec![json!(""); values.text.len()], Value::Null),
        (false, true) => json!(""),
        (false, false) => Value::Null,
    };
    m.insert("DESCRIPTION".into(), description.clone());
    m.insert("~DESCRIPTION".into(), description);
    if prop.kind == PropertyType::Enum {
        enum_keys(prop, values, &mut m);
    } else {
        for key in ["VALUE_ENUM", "VALUE_XML_ID", "VALUE_SORT"] {
            m.insert(key.into(), Value::Null);
        }
    }
    m
}

fn enum_keys(prop: &PropertySchema, values: &Values, m: &mut Map<String, Value>) {
    let mut texts = Vec::new();
    let mut xml_ids = Vec::new();
    let mut sorts = Vec::new();
    let mut ids = Vec::new();
    for text in values.text.iter().map(plain) {
        let position = prop.values.iter().position(|v| *v == text);
        xml_ids.push(
            prop.value_xml_ids
                .get(&text)
                .map_or(Value::Null, |x| json!(x)),
        );
        sorts.push(position.map_or(Value::Null, |i| json!(((i + 1) * 100).to_string())));
        ids.push(
            prop.value_ids
                .get(&text)
                .map_or(Value::Null, |id| json!(id.to_string())),
        );
        texts.push(json!(text));
    }
    m.insert("VALUE_ENUM".into(), shape(prop, texts, Value::Null));
    m.insert("VALUE_XML_ID".into(), shape(prop, xml_ids, Value::Null));
    m.insert("VALUE_SORT".into(), shape(prop, sorts, Value::Null));
    m.insert("VALUE_ENUM_ID".into(), shape(prop, ids, Value::Null));
}
