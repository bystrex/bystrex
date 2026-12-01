//! Record fields in Bitrix form: uppercase keys, dates in the site format,
//! property values in `PROPERTY_VALUES` by code or numeric property ID.

use bystrex_core::schema::{PropertySchema, PropertyType};
use serde_json::{json, Map, Value};

use crate::getlist::model::find_prop;
use crate::getlist::value;

/// Field value: the first key found among the synonyms (`ACTIVE_FROM` and `DATE_ACTIVE_FROM`).
pub(crate) fn get<'a>(fields: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|k| fields.get(*k))
}

pub(crate) fn is_empty(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        Value::Array(items) => items.iter().all(is_empty),
        Value::Bool(b) => !b,
        _ => false,
    }
}

/// Text of a value; `null` is an empty string.
pub(crate) fn text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        other => value::text(other),
    }
}

/// An integer from a number or a string.
pub(crate) fn int(v: &Value) -> Option<i64> {
    value::int(v).or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

/// Flag: `Y`/`N`, `true`/`false`, `1`/`0`.
pub(crate) fn flag(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64() != Some(0),
        other => text(other).trim().eq_ignore_ascii_case("Y"),
    }
}

/// Site date → `YYYY-MM-DD HH:MM:SS`; empty gives `None`. The format is checked beforehand.
pub(crate) fn date(v: &Value) -> Option<String> {
    value::strict_site_date(&text(v)).map(value::format_iso)
}

/// Values of one property: an array, `{VALUE: ...}`, a map `n0 → value` or a scalar.
fn flatten(v: &Value, out: &mut Vec<Value>) {
    match v {
        Value::Array(items) => items.iter().for_each(|i| flatten(i, out)),
        Value::Object(map) => match map.get("VALUE") {
            Some(inner) => flatten(inner, out),
            None => map.values().for_each(|i| flatten(i, out)),
        },
        other if !is_empty(other) => out.push(other.clone()),
        _ => {}
    }
}

/// Value for storage: for a list, the option text (an option ID is translated);
/// for numbers and links, a number.
fn stored(prop: &PropertySchema, v: Value) -> Value {
    match prop.kind {
        PropertyType::Enum => match int(&v) {
            Some(id) => prop
                .value_ids
                .iter()
                .find(|(_, vid)| **vid == id)
                .map_or(v, |(text, _)| json!(text)),
            None => v,
        },
        PropertyType::Number => match value::text(&v).trim().replace(',', ".").parse::<f64>() {
            Ok(n) if n.fract() == 0.0 && n.abs() < 9e15 => json!(n as i64),
            Ok(n) => json!(n),
            Err(_) => v,
        },
        PropertyType::Element | PropertyType::Section => int(&v).map_or(v, |id| json!(id)),
        _ => json!(value::text(&v)),
    }
}

/// Values of one property in storage form; empty gives `None`.
pub(crate) fn prop_value(prop: &PropertySchema, raw: &Value) -> Option<Value> {
    let mut items = Vec::new();
    flatten(raw, &mut items);
    let mut items: Vec<Value> = items.into_iter().map(|v| stored(prop, v)).collect();
    if items.is_empty() {
        None
    } else if prop.multiple {
        Some(Value::Array(items))
    } else {
        Some(items.swap_remove(0))
    }
}

/// Properties from `PROPERTY_VALUES`: property code → value. Unknown ones are skipped.
pub(crate) fn props<'a>(
    schema: &'a [PropertySchema],
    values: &'a Map<String, Value>,
) -> impl Iterator<Item = (&'a PropertySchema, Option<Value>)> {
    values
        .iter()
        .filter_map(|(key, raw)| find_prop(schema, key).map(|p| (p, prop_value(p, raw))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prop(kind: PropertyType, multiple: bool) -> PropertySchema {
        serde_json::from_value(json!({
            "code": "P", "name": "P", "type": kind, "multiple": multiple,
            "values": ["Red", "Blue"], "value_ids": {"Red": 5, "Blue": 6},
        }))
        .unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn values_take_storage_form() {
        let colors = prop(PropertyType::Enum, true);
        assert_eq!(
            prop_value(&colors, &json!([5, "6"])),
            Some(json!(["Red", "Blue"]))
        );
        let price = prop(PropertyType::Number, false);
        assert_eq!(
            prop_value(&price, &json!({"VALUE": "12,5"})),
            Some(json!(12.5))
        );
        assert_eq!(
            prop_value(&price, &json!({"n0": {"VALUE": "7"}})),
            Some(json!(7))
        );
        assert_eq!(prop_value(&price, &json!("")), None);
        let link = prop(PropertyType::Element, false);
        assert_eq!(prop_value(&link, &json!("15")), Some(json!(15)));
    }
}
