//! Comparing infoblock properties: what changed between the applied schema
//! (in the database) and the schema in files, and whether a value fits the new property.

use serde_json::Value;

use crate::schema::{PropertySchema, PropertyType};

#[derive(Debug, Clone, PartialEq)]
pub enum PropChange {
    Added,
    /// The property is no longer in the files; its values are deleted only with confirmation.
    Removed,
    /// Something that affects values changed: type, value list, multiplicity.
    Values(Vec<&'static str>),
    /// The description changed without affecting values: name, filter and sort flags.
    Described(Vec<&'static str>),
}

impl PropChange {
    /// Whether element values need to be checked and rewritten.
    pub fn touches_values(&self) -> bool {
        matches!(self, Self::Removed | Self::Values(_))
    }
}

/// Property changes: property code → what happened to it. The order is as in the new files,
/// removed ones at the end.
pub fn diff_properties(
    old: &[PropertySchema],
    new: &[PropertySchema],
) -> Vec<(String, PropChange)> {
    let mut out = Vec::new();
    for p in new {
        let Some(before) = old.iter().find(|o| o.code == p.code) else {
            out.push((p.code.clone(), PropChange::Added));
            continue;
        };
        let mut values = Vec::new();
        if before.kind != p.kind {
            values.push("type");
        }
        if before.multiple && !p.multiple {
            values.push("multiple");
        }
        if p.kind == PropertyType::Enum && before.values.iter().any(|v| !p.values.contains(v)) {
            values.push("values");
        }
        if !values.is_empty() {
            out.push((p.code.clone(), PropChange::Values(values)));
            continue;
        }
        let described: Vec<&'static str> = [
            ("name", before.name != p.name),
            ("multiple", before.multiple != p.multiple),
            ("required", before.required != p.required),
            ("filterable", before.filterable != p.filterable),
            ("sortable", before.sortable != p.sortable),
            ("reference", before.reference != p.reference),
            ("values", before.values != p.values),
            ("value_xml_ids", before.value_xml_ids != p.value_xml_ids),
            ("value_ids", before.value_ids != p.value_ids),
            ("legacy_id", before.legacy_id != p.legacy_id),
        ]
        .into_iter()
        .filter_map(|(name, changed)| changed.then_some(name))
        .collect();
        if !described.is_empty() {
            out.push((p.code.clone(), PropChange::Described(described)));
        }
    }
    for o in old.iter().filter(|o| new.iter().all(|p| p.code != o.code)) {
        out.push((o.code.clone(), PropChange::Removed));
    }
    out
}

/// The property value under the new schema: converted, if possible without loss,
/// otherwise `None`. For a multiple property, unfitting items are dropped.
pub fn fit(prop: &PropertySchema, value: &Value) -> Option<Value> {
    match value {
        Value::Null => None,
        Value::Array(items) if prop.multiple => {
            let fitted: Vec<Value> = items.iter().filter_map(|v| fit_one(prop, v)).collect();
            (fitted.len() == items.len()).then_some(Value::Array(fitted))
        }
        Value::Array(items) => match items.as_slice() {
            [] => None,
            [one] => fit_one(prop, one),
            _ => None,
        },
        one if prop.multiple => fit_one(prop, one).map(|v| Value::Array(vec![v])),
        one => fit_one(prop, one),
    }
}

/// Like [`fit`], but for a multiple property unfitting items are dropped
/// and fitting ones stay. This is how values are rewritten after confirmation.
pub fn fit_partial(prop: &PropertySchema, value: &Value) -> Option<Value> {
    match value {
        Value::Array(items) if prop.multiple => {
            let kept: Vec<Value> = items.iter().filter_map(|v| fit_one(prop, v)).collect();
            (!kept.is_empty()).then_some(Value::Array(kept))
        }
        _ => fit(prop, value),
    }
}

fn fit_one(prop: &PropertySchema, value: &Value) -> Option<Value> {
    let text = match value {
        Value::String(s) => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(if *b { "Y" } else { "N" }.to_owned()),
        _ => None,
    };
    match prop.kind {
        PropertyType::Number => match value {
            Value::Number(_) => Some(value.clone()),
            _ => {
                let text = text?.replace(',', ".");
                if let Ok(n) = text.parse::<i64>() {
                    return Some(Value::from(n));
                }
                let n: f64 = text.parse().ok()?;
                serde_json::Number::from_f64(n).map(Value::Number)
            }
        },
        PropertyType::Element | PropertyType::Section => match value {
            Value::Number(n) if n.is_i64() => Some(value.clone()),
            _ => text?.parse::<i64>().ok().map(Value::from),
        },
        PropertyType::Bool => match value {
            Value::Bool(_) => Some(value.clone()),
            _ => match text?.to_uppercase().as_str() {
                "Y" | "1" | "TRUE" | "ДА" => Some(Value::Bool(true)),
                "N" | "0" | "FALSE" | "НЕТ" => Some(Value::Bool(false)),
                _ => None,
            },
        },
        PropertyType::Enum if !prop.values.is_empty() => {
            let text = text?;
            prop.values.contains(&text).then_some(Value::String(text))
        }
        _ => match value {
            Value::String(_) => Some(value.clone()),
            _ => text.map(Value::String),
        },
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn prop(code: &str, kind: PropertyType) -> PropertySchema {
        PropertySchema {
            code: code.into(),
            name: code.into(),
            kind,
            multiple: false,
            required: false,
            filterable: false,
            sortable: false,
            reference: None,
            values: Vec::new(),
            value_xml_ids: Default::default(),
            value_ids: Default::default(),
            legacy_id: None,
        }
    }

    #[test]
    fn diff_and_fit() {
        let old = [
            prop("A", PropertyType::String),
            prop("B", PropertyType::String),
        ];
        let mut a = prop("A", PropertyType::Number);
        a.filterable = true;
        let new = [a.clone(), prop("C", PropertyType::Bool)];
        let changes = diff_properties(&old, &new);
        assert_eq!(
            changes,
            [
                ("A".into(), PropChange::Values(vec!["type"])),
                ("C".into(), PropChange::Added),
                ("B".into(), PropChange::Removed),
            ]
        );
        assert_eq!(fit(&a, &json!("12,5")), Some(json!(12.5)));
        assert_eq!(fit(&a, &json!("many")), None);
        a.multiple = true;
        assert_eq!(fit(&a, &json!(["1", "x"])), None);
        assert_eq!(fit(&a, &json!("3")), Some(json!([3])));
    }
}
