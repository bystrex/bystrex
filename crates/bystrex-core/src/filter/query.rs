//! Selection from filter form parameters: `?f.city=moskva&f.city=kazan&f.salary.from=90000`.

use std::collections::BTreeMap;

use super::{facet_kind, find_property, is_key, parse_num, FacetKind, FilterSpec, Selection};
use crate::schema::IblockSchema;

/// Prefix of filter parameters in the query string.
pub const PARAM_PREFIX: &str = "f.";

impl FilterSpec {
    /// Parses a decoded query string. `None` means it has no filter parameters;
    /// other parameters (`page`, ad tags) do not interfere.
    pub fn from_query(query: &str, schema: &IblockSchema) -> Option<Result<Self, String>> {
        let params: Vec<(&str, &str)> = query
            .split('&')
            .filter_map(|pair| {
                let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                Some((key.strip_prefix(PARAM_PREFIX)?, value.trim()))
            })
            .collect();
        if params.is_empty() {
            return None;
        }
        Some(collect(&params, schema))
    }
}

fn collect(params: &[(&str, &str)], schema: &IblockSchema) -> Result<FilterSpec, String> {
    let mut values: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut ranges: BTreeMap<String, (Option<f64>, Option<f64>)> = BTreeMap::new();
    for (name, value) in params {
        let (code, bound) = match name.rsplit_once('.') {
            Some((code, bound @ ("from" | "to"))) => (code, Some(bound)),
            _ => (*name, None),
        };
        let property = find_property(schema, code)?;
        let kind = facet_kind(property);
        match (kind, bound) {
            (Some(FacetKind::Range), Some(bound)) => {
                let number = match *value {
                    "" => None,
                    text => Some(
                        parse_num(text)
                            .ok_or_else(|| format!("{name}: \"{text}\" is not a number"))?,
                    ),
                };
                let entry = ranges.entry(property.code.clone()).or_default();
                if bound == "from" {
                    entry.0 = number;
                } else {
                    entry.1 = number;
                }
            }
            (Some(FacetKind::Values), None) => {
                let key = value.to_lowercase();
                if !key.is_empty() && !is_key(&key) {
                    return Err(format!("{name}: invalid value \"{value}\""));
                }
                values.entry(property.code.clone()).or_default().push(key);
            }
            _ => return Err(format!("parameter f.{name} does not fit the property")),
        }
    }
    let mut spec = FilterSpec::default();
    for (code, keys) in values {
        spec.insert(&code, Selection::Values(keys))?;
    }
    for (code, (from, to)) in ranges {
        spec.insert(&code, Selection::Range { from, to })?;
    }
    Ok(spec)
}
