//! Smart filter value labels for reference tables. The index stores the record's external
//! code (the legacy filter address is built from it too), while the visitor
//! sees the reference table record name.

use std::collections::HashMap;

use bystrex_core::schema::{IblockSchema, PropertyType};
use bystrex_db::{references, Db, DbError};
use bystrex_search::{Facet, FacetValue};

/// (property code, value key) → reference table record name.
pub(crate) type Names = HashMap<(String, String), String>;

/// Record names for the schema's reference table facets.
pub(crate) async fn load(
    db: &Db,
    schema: &IblockSchema,
    facets: &[Facet],
) -> Result<Names, DbError> {
    let mut out = Names::new();
    for facet in facets {
        let Some(reference) = schema
            .properties
            .iter()
            .find(|p| p.code == facet.code && p.kind == PropertyType::Reference)
            .and_then(|p| p.reference.as_deref())
        else {
            continue;
        };
        let codes: Vec<String> = facet.values.iter().map(|v| v.label.clone()).collect();
        let items = references::by_xml_ids(db, reference, &codes).await?;
        for v in &facet.values {
            if let Some(item) = items.iter().find(|i| i.xml_id == v.label) {
                out.insert((facet.code.clone(), v.key.clone()), item.name.clone());
            }
        }
    }
    Ok(out)
}

/// The value label for the visitor.
pub(crate) fn label<'a>(names: &'a Names, code: &str, value: &'a FacetValue) -> &'a str {
    names
        .get(&(code.to_owned(), value.key.clone()))
        .map_or(value.label.as_str(), String::as_str)
}
