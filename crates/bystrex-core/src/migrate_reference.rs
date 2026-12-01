//! Reference book migration (the counterpart of Highload blocks): the `reference` record is
//! the reference book with its field description, `reference_item` is one of its records. The reference book
//! becomes `schema/<code>.auto.toml` with a `[reference]` table, records become database
//! rows. An infoblock property with `type = "reference"` stores the record's external code
//! (`UF_XML_ID`), and the template shows its name.
//!
//! Records are untrusted: codes, lengths and the number of fields are checked.

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::schema::{is_code, PropertySchema, PropertyType, ReferenceSchema};

const MAX_TEXT: usize = 255;
const MAX_FIELDS: usize = 200;
/// Limit for one record's field values in JSON, in bytes.
pub const MAX_PROPS: usize = 64 * 1024;

/// Names taken by reference record columns.
const RESERVED: &[&str] = &[
    "ID",
    "NAME",
    "XML_ID",
    "SORT",
    "UF_NAME",
    "UF_XML_ID",
    "UF_SORT",
];

fn default_sort() -> i64 {
    100
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceRecord {
    /// Reference book code: the table name of the previous Highload block (`eshop_color_reference`).
    pub code: String,
    pub name: String,
    /// Record fields other than the name, external code and sort.
    #[serde(default)]
    pub fields: Vec<PropertySchema>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceItemRecord {
    /// Reference book code.
    pub reference: String,
    /// Record ID in the previous system.
    #[serde(default)]
    pub id: Option<i64>,
    /// External code (`UF_XML_ID`): the element property stores it.
    pub xml_id: String,
    pub name: String,
    #[serde(default = "default_sort")]
    pub sort: i64,
    /// Field values, like an element's `props`; a file is a `media` record ID.
    #[serde(default)]
    pub props: Map<String, Value>,
}

/// A string within the length limit and without control characters.
fn plain(text: &str, max: usize) -> bool {
    let t = text.trim();
    !t.is_empty() && t.len() <= max && !t.chars().any(char::is_control)
}

impl ReferenceRecord {
    /// Record errors; an empty list means the record is valid.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !is_code(&self.code) || self.code.len() > 100 {
            out.push("reference book code: Latin letters, digits and _".to_owned());
        }
        if !plain(&self.name, MAX_TEXT) {
            out.push("empty or invalid name".to_owned());
        }
        if self.fields.len() > MAX_FIELDS {
            out.push("too many fields".to_owned());
        }
        for (i, f) in self.fields.iter().enumerate() {
            let code = f.code.as_str();
            if !is_code(code) || code.len() > 100 || RESERVED.contains(&code) {
                out.push(format!("field \"{}\": invalid code", code.escape_debug()));
            } else if self.fields[..i].iter().any(|o| o.code == code) {
                out.push(format!("field \"{code}\" is declared twice"));
            }
            if f.kind == PropertyType::Reference || f.reference.is_some() || f.filterable {
                out.push(format!(
                    "field \"{}\": reference book links and filters are not supported for reference book fields",
                    code.escape_debug()
                ));
            }
        }
        out
    }

    /// Reference book schema for `schema/<code>.auto.toml`.
    pub fn schema(&self) -> ReferenceSchema {
        ReferenceSchema {
            code: self.code.clone(),
            name: self.name.trim().to_owned(),
            properties: self.fields.clone(),
        }
    }
}

impl ReferenceItemRecord {
    /// Why the record is not migrated.
    pub fn invalid(&self) -> Option<String> {
        if !is_code(&self.reference) {
            return Some("invalid reference book code".into());
        }
        if !plain(&self.xml_id, MAX_TEXT) {
            return Some("empty or invalid external code".into());
        }
        if !plain(&self.name, 4096) {
            return Some("empty or invalid name".into());
        }
        if self.id.is_some_and(|id| id <= 0) {
            return Some("id must be positive".into());
        }
        let size = serde_json::to_string(&self.props).map_or(usize::MAX, |s| s.len());
        if self.props.len() > MAX_FIELDS || size > MAX_PROPS {
            return Some("field values are too large".into());
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn records_are_checked() {
        let good: ReferenceRecord = serde_json::from_value(json!({
            "code": "color_reference", "name": "Colors",
            "fields": [{"code": "UF_FILE", "name": "Image", "type": "file"}]
        }))
        .unwrap_or_else(|e| panic!("{e}"));
        assert!(good.problems().is_empty());
        assert_eq!(good.schema().properties.len(), 1);
        let bad: ReferenceRecord = serde_json::from_value(json!({
            "code": "../x", "name": " ",
            "fields": [{"code": "UF_NAME", "name": "x", "type": "string"}, {"code": "A", "name": "a", "type": "reference", "reference": "x"},
                       {"code": "A", "name": "b", "type": "string"}]
        }))
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(bad.problems().len(), 5, "{:?}", bad.problems());

        let item: ReferenceItemRecord = serde_json::from_value(json!({
            "reference": "color_reference", "xml_id": "red", "name": "Red"
        }))
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((item.sort, item.invalid()), (100, None));
        let mut huge = item.clone();
        huge.props
            .insert("UF_X".into(), json!("x".repeat(MAX_PROPS)));
        assert!(huge.invalid().is_some());
        assert!(ReferenceItemRecord {
            xml_id: "a\nb".into(),
            ..item.clone()
        }
        .invalid()
        .is_some());
        assert!(ReferenceItemRecord {
            reference: "a b".into(),
            ..item
        }
        .invalid()
        .is_some());
    }
}
