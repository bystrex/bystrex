//! The previous filter address format: `…/filter/city-is-москва-or-казань/salary-from-1-to-5/apply/`.
//!
//! Parsing repeats the previous system's behavior:
//! - the property code is lowercase or the numeric `legacy_id`; other case is not recognized;
//! - the value is the value itself in lowercase with `/` replaced by `-`; for a list, its external code;
//! - unknown properties, values and unreadable segments are silently skipped;
//! - one property in several segments: the conditions are merged.
//!
//! Building (`build_url` cases): properties in schema order, within a property
//! values in display order (for a list, schema order; for others, by the uppercase
//! label), the first after `-is-`, the rest after `-or-`; a value with no
//! address form is skipped; a range is `-from-…-to-…`; nothing selected gives `clear`.

use std::collections::BTreeMap;

use super::{facet_kind, format_num, parse_num, FacetKind, FilterSpec, Selection};
use crate::schema::{IblockSchema, PropertySchema, PropertyType};

/// Segments of the previous address before matching values.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LegacyFilter {
    /// Property code → values from the address, as written (not re-encoded).
    pub values: BTreeMap<String, Vec<String>>,
    pub ranges: BTreeMap<String, (Option<f64>, Option<f64>)>,
}

/// How a property value was written in the previous address (decoded).
/// `None` means the value did not go into the address (the list value has no external code).
pub fn legacy_segment(property: &PropertySchema, label: &str) -> Option<String> {
    let source = if property.kind == PropertyType::Enum && !property.value_xml_ids.is_empty() {
        property.value_xml_ids.get(label)?.as_str()
    } else {
        label
    };
    (!source.is_empty()).then(|| source.to_lowercase().replace('/', "-"))
}

fn find<'a>(schema: &'a IblockSchema, code: &str) -> Option<&'a PropertySchema> {
    schema.properties.iter().find(|p| {
        p.filterable
            && facet_kind(p).is_some()
            && (p.code.to_lowercase() == code
                || p.legacy_id.is_some_and(|id| id.to_string() == code))
    })
}

/// `from-1-to-5`, `to-5-from-1`, `from-1`, `to-5`, `from-` → bounds; a non-numeric one gives no bound.
fn bounds(mut rest: &str) -> Option<(Option<f64>, Option<f64>)> {
    let (mut from, mut to, mut seen) = (None, None, false);
    loop {
        let (is_from, tail) = match (rest.strip_prefix("from-"), rest.strip_prefix("to-")) {
            (Some(tail), _) => (true, tail),
            (_, Some(tail)) => (false, tail),
            _ => break,
        };
        let cut = ["-from-", "-to-"]
            .iter()
            .filter_map(|sep| tail.find(sep))
            .min()
            .unwrap_or(tail.len());
        let value = parse_num(&tail[..cut]);
        if is_from {
            from = value;
        } else {
            to = value;
        }
        seen = true;
        rest = tail.get(cut + 1..).unwrap_or("");
    }
    (seen && rest.is_empty()).then_some((from, to))
}

impl LegacyFilter {
    /// Parses decoded segments between `filter/` and `apply/`.
    pub fn parse(segments: &str, schema: &IblockSchema) -> Self {
        let mut out = Self::default();
        for segment in segments.split('/').filter(|s| !s.is_empty()) {
            let Some((code, rest)) = segment.split_once('-') else {
                continue;
            };
            let Some(property) = find(schema, code) else {
                continue;
            };
            match facet_kind(property) {
                Some(FacetKind::Values) => {
                    let Some(list) = rest.strip_prefix("is-") else {
                        continue;
                    };
                    // The previous system did not parse a value containing "-is-": the segment is dropped.
                    if list.contains("-is-") {
                        continue;
                    }
                    let entry = out.values.entry(property.code.clone()).or_default();
                    for token in list.split("-or-").filter(|t| !t.is_empty()) {
                        if !entry.iter().any(|t| t == token) {
                            entry.push(token.to_owned());
                        }
                    }
                }
                Some(FacetKind::Range) => {
                    if let Some((from, to)) = bounds(rest) {
                        let entry = out.ranges.entry(property.code.clone()).or_default();
                        entry.0 = from.or(entry.0);
                        entry.1 = to.or(entry.1);
                    }
                }
                None => {}
            }
        }
        out
    }

    /// Matches values from the address against list values: `known(code)` gives
    /// "key — label" pairs in display order. A missing value is skipped;
    /// if several match, the first is taken.
    pub fn resolve(
        &self,
        schema: &IblockSchema,
        known: impl Fn(&str) -> Vec<(String, String)>,
    ) -> FilterSpec {
        let mut spec = FilterSpec::default();
        for property in &schema.properties {
            if let Some(tokens) = self.values.get(&property.code) {
                let values = known(&property.code);
                let keys: Vec<String> = tokens
                    .iter()
                    .filter_map(|token| {
                        values.iter().find_map(|(key, label)| {
                            (legacy_segment(property, label).as_deref() == Some(token.as_str()))
                                .then(|| key.clone())
                        })
                    })
                    .collect();
                // There can be no repeat: each property is inserted once.
                let _ = spec.insert(&property.code, Selection::Values(keys));
            }
            if let Some((from, to)) = self.ranges.get(&property.code) {
                let range = Selection::Range {
                    from: *from,
                    to: *to,
                };
                let _ = spec.insert(&property.code, range);
            }
        }
        spec
    }
}

/// Property code in the previous address: lowercase; for a property that had
/// no code (it got the code `P<number>` during migration), the previous number.
fn legacy_code(property: &PropertySchema) -> String {
    match property.legacy_id {
        Some(id) if property.code.eq_ignore_ascii_case(&format!("P{id}")) => id.to_string(),
        _ => property.code.to_lowercase(),
    }
}

/// Segments of the previous address without `filter/` and `apply/`; with nothing selected, `clear`.
/// `known(code)` gives "key — label" pairs of the property's values.
pub fn legacy_segments(
    spec: &FilterSpec,
    schema: &IblockSchema,
    known: impl Fn(&str) -> Vec<(String, String)>,
) -> String {
    let mut parts = Vec::new();
    for property in &schema.properties {
        let Some(selection) = spec.items.get(&property.code) else {
            continue;
        };
        let code = legacy_code(property);
        match selection {
            Selection::Values(keys) => {
                let mut labels: Vec<String> = known(&property.code)
                    .into_iter()
                    .filter(|(key, _)| keys.contains(key))
                    .map(|(_, label)| label)
                    .collect();
                if property.kind != PropertyType::Enum {
                    labels.sort_by_key(|label| label.to_uppercase());
                }
                let values: Vec<String> = labels
                    .iter()
                    .filter_map(|label| legacy_segment(property, label))
                    .collect();
                if !values.is_empty() {
                    parts.push(format!("{code}-is-{}", values.join("-or-")));
                }
            }
            Selection::Range { from, to } => {
                let mut part = code;
                if let Some(from) = from {
                    part.push_str(&format!("-from-{}", format_num(*from)));
                }
                if let Some(to) = to {
                    part.push_str(&format!("-to-{}", format_num(*to)));
                }
                parts.push(part);
            }
        }
    }
    if parts.is_empty() {
        "clear".to_owned()
    } else {
        parts.join("/")
    }
}
