//! Smart filter: selected values and filter addresses.
//!
//! The canonical address is `<list or section address>f/<code>-<value>,<value>/<code>-<from>..<to>/`,
//! for example `/vacancies/f/city-kazan,moskva/salary-90000..200000/`. Segments follow the order
//! of properties in the schema, values are alphabetical, so each selection has one address.
//!
//! The previous format is read: `<…>filter/<code>-is-<v>-or-<v>/<code>-from-<n>-to-<n>/apply/`,
//! as well as `<…>filter/clear/apply/`, a reset filter.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::schema::{FilterUrls, IblockSchema, PropertySchema, PropertyType};
use crate::translit::slug;

#[cfg(test)]
mod compat_tests;
mod legacy;
mod query;
#[cfg(test)]
mod tests;

pub use legacy::{legacy_segment, legacy_segments, LegacyFilter};
pub use query::PARAM_PREFIX;

/// How a property is filtered: by a list of values or by a range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FacetKind {
    Values,
    Range,
}

/// Property type → facet kind; `None` means no filter is built for this type.
pub fn facet_kind(property: &PropertySchema) -> Option<FacetKind> {
    match property.kind {
        PropertyType::Number => Some(FacetKind::Range),
        PropertyType::String
        | PropertyType::Enum
        | PropertyType::Bool
        | PropertyType::Reference
        | PropertyType::Element
        | PropertyType::Section => Some(FacetKind::Values),
        PropertyType::Text | PropertyType::Html | PropertyType::Date | PropertyType::File => None,
    }
}

/// Value key in the filter address: the label's symbolic code without leading or trailing hyphens.
pub fn value_key(label: &str) -> String {
    slug(label).trim_matches('-').to_owned()
}

/// Element property values for the filter: "address key — label" pairs.
/// The key is the label transliterated: "Санкт-Петербург" → `sankt-peterburg`.
pub fn value_keys(property: &PropertySchema, value: &Value) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut push = |key: String, label: String| {
        if !key.is_empty() && !out.iter().any(|(k, _)| *k == key) {
            out.push((key, label));
        }
    };
    let items = match value {
        Value::Array(items) => items.iter().collect(),
        other => vec![other],
    };
    for item in items {
        let text = match item {
            Value::String(s) => s.trim().to_owned(),
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => if *b { "Y" } else { "N" }.to_owned(),
            _ => continue,
        };
        if property.kind == PropertyType::Bool {
            match text.to_lowercase().as_str() {
                "y" | "1" | "true" | "да" => push("y".to_owned(), "Yes".to_owned()),
                "n" | "0" | "false" | "no" | "" => push("n".to_owned(), "No".to_owned()),
                _ => {}
            }
        } else {
            push(value_key(&text), text);
        }
    }
    out
}

/// Numeric property values (a number or a string with a number).
pub fn number_values(value: &Value) -> Vec<f64> {
    let items = match value {
        Value::Array(items) => items.iter().collect(),
        other => vec![other],
    };
    items
        .into_iter()
        .filter_map(|item| match item {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => parse_num(s.trim()),
            _ => None,
        })
        .collect()
}

fn parse_num(text: &str) -> Option<f64> {
    text.replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

/// A number for the address: `90000`, `12.5`.
pub fn format_num(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        value.to_string()
    }
}

/// Selection by one property.
#[derive(Debug, Clone, PartialEq)]
pub enum Selection {
    /// Value keys, alphabetical, without repeats. Values are joined with "or".
    Values(Vec<String>),
    /// Inclusive bounds.
    Range { from: Option<f64>, to: Option<f64> },
}

/// Filter selection: property code → selection. Properties are joined with "and".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FilterSpec {
    pub items: BTreeMap<String, Selection>,
}

/// A filter address split into the base (list or section) and segments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilterPath<'a> {
    /// List or section address, with a trailing slash.
    pub base: &'a str,
    pub segments: &'a str,
    /// The previous `filter/…/apply/` format.
    pub legacy: bool,
}

/// Finds a filter address in the path. The base still has to be found among lists and sections.
pub fn split_path(path: &str) -> Option<FilterPath<'_>> {
    if let Some(head) = path.strip_suffix("/apply/") {
        if let Some(at) = head.find("/filter/") {
            return Some(FilterPath {
                base: &path[..=at],
                segments: &head[at + "/filter/".len()..],
                legacy: true,
            });
        }
    }
    let at = path.find("/f/")?;
    let segments = path[at + "/f/".len()..].strip_suffix('/')?;
    (!segments.is_empty()).then_some(FilterPath {
        base: &path[..=at],
        segments,
        legacy: false,
    })
}

fn find_property<'a>(schema: &'a IblockSchema, code: &str) -> Result<&'a PropertySchema, String> {
    let property = schema
        .properties
        .iter()
        .find(|p| p.code.eq_ignore_ascii_case(code))
        .ok_or_else(|| format!("infoblock {} has no property \"{code}\"", schema.code()))?;
    if !property.filterable || facet_kind(property).is_none() {
        return Err(format!(
            "no filter is built for property \"{}\"",
            property.code
        ));
    }
    Ok(property)
}

fn is_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

impl FilterSpec {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Adds a selection; an empty selection is not added.
    pub fn insert(&mut self, code: &str, selection: Selection) -> Result<(), String> {
        let selection = match selection {
            Selection::Values(mut keys) => {
                keys.retain(|k| !k.is_empty());
                keys.sort();
                keys.dedup();
                if keys.is_empty() {
                    return Ok(());
                }
                Selection::Values(keys)
            }
            Selection::Range {
                from: None,
                to: None,
            } => return Ok(()),
            range => range,
        };
        if self.items.insert(code.to_owned(), selection).is_some() {
            return Err(format!("property \"{code}\" is given twice in the filter"));
        }
        Ok(())
    }

    /// Parses canonical address segments: `city-kazan,moskva/salary-90000..`.
    pub fn parse_canonical(segments: &str, schema: &IblockSchema) -> Result<Self, String> {
        let mut spec = Self::default();
        for segment in segments.split('/').filter(|s| !s.is_empty()) {
            let (code, rest) = segment
                .split_once('-')
                .ok_or_else(|| format!("filter segment \"{segment}\": expected code-value"))?;
            let property = find_property(schema, code)?;
            let selection = match facet_kind(property) {
                Some(FacetKind::Range) => {
                    let (from, to) = rest
                        .split_once("..")
                        .ok_or_else(|| format!("segment \"{segment}\": expected from..to"))?;
                    let bound = |s: &str| match s {
                        "" => Ok(None),
                        s => parse_num(s).map(Some).ok_or_else(|| {
                            format!("segment \"{segment}\": \"{s}\" is not a number")
                        }),
                    };
                    Selection::Range {
                        from: bound(from)?,
                        to: bound(to)?,
                    }
                }
                _ => {
                    let keys: Vec<String> = rest.split(',').map(str::to_owned).collect();
                    if let Some(bad) = keys.iter().find(|k| !is_key(k)) {
                        return Err(format!("segment \"{segment}\": invalid value \"{bad}\""));
                    }
                    Selection::Values(keys)
                }
            };
            spec.insert(&property.code, selection)?;
        }
        Ok(spec)
    }

    /// Canonical address segments with a trailing slash; an empty string means no filter.
    pub fn segments(&self, schema: &IblockSchema) -> String {
        let mut out = String::new();
        for property in &schema.properties {
            let Some(selection) = self.items.get(&property.code) else {
                continue;
            };
            let code = property.code.to_lowercase();
            match selection {
                Selection::Values(keys) => out.push_str(&format!("{code}-{}/", keys.join(","))),
                Selection::Range { from, to } => out.push_str(&format!(
                    "{code}-{}..{}/",
                    from.map(format_num).unwrap_or_default(),
                    to.map(format_num).unwrap_or_default()
                )),
            }
        }
        out
    }

    /// The selection's canonical address from the list or section address: short or,
    /// if the schema says so, as in Bitrix. `known(code)` gives "key — label" pairs
    /// of values; needed only for Bitrix addresses.
    pub fn url(
        &self,
        base: &str,
        schema: &IblockSchema,
        known: impl Fn(&str) -> Vec<(String, String)>,
    ) -> String {
        if self.is_empty() {
            return base.to_owned();
        }
        match schema.header.filter_urls {
            FilterUrls::Short => format!("{base}f/{}", self.segments(schema)),
            FilterUrls::Bitrix => format!(
                "{base}filter/{}/apply/",
                legacy::legacy_segments(self, schema, known)
            ),
        }
    }

    /// The same selection with a value toggled, for a checkbox link.
    pub fn toggled(&self, code: &str, key: &str) -> Self {
        let mut next = self.clone();
        let mut keys = match next.items.remove(code) {
            Some(Selection::Values(keys)) => keys,
            _ => Vec::new(),
        };
        match keys.iter().position(|k| k == key) {
            Some(at) => {
                keys.remove(at);
            }
            None => keys.push(key.to_owned()),
        }
        // There can be no repeat: the property was just removed.
        let _ = next.insert(code, Selection::Values(keys));
        next
    }
}
