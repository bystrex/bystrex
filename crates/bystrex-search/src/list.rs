//! An infoblock list with a faceted filter: selection, order and facet counts.
//!
//! Values within a property are combined with OR, properties with AND.
//! A value's count is how many elements would remain if it were added to the selection:
//! for a property with a selection it is counted ignoring that property's own selection.

use std::collections::HashMap;
use std::ops::Bound;

use bystrex_core::filter::{FacetKind, FilterSpec, Selection};
use bystrex_core::schema::{IblockSchema, PropertyType};
use serde::Serialize;
use serde_json::{json, Map, Value};
use tantivy::aggregation::agg_req::Aggregations;
use tantivy::aggregation::{AggregationCollector, AggregationLimitsGuard};
use tantivy::collector::{Count, TopDocs};
use tantivy::query::{BooleanQuery, EmptyQuery, Occur, Query, RangeQuery, TermQuery, TermSetQuery};
use tantivy::schema::IndexRecordOption;
use tantivy::{Searcher, Term};

use crate::error::SearchError;
use crate::fields::{FacetDef, SEP};
use crate::index::SearchIndex;
use crate::order::Order;

/// The filter shows no more values than this for one property.
const MAX_VALUES: u32 = 1000;

type Clauses = Vec<(Occur, Box<dyn Query>)>;

/// A list page request.
pub struct ListQuery<'a> {
    pub schema: &'a IblockSchema,
    /// Section: its elements and those of subsections. `None` means the whole infoblock.
    pub section: Option<i64>,
    pub filter: &'a FilterSpec,
    pub offset: usize,
    pub limit: usize,
    /// The moment activity dates are checked against, Unix seconds.
    pub now: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FacetValue {
    pub key: String,
    pub label: String,
    pub count: u64,
    pub selected: bool,
    /// The value cannot be selected: with it the selection is empty.
    pub disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Facet {
    pub code: String,
    pub name: String,
    /// `values` is a list of values, `range` a numeric range.
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub values: Vec<FacetValue>,
    /// Range bounds over the whole list (ignoring the filter).
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// Selected bounds.
    pub from: Option<f64>,
    pub to: Option<f64>,
    /// Bounds given the selection on other properties; `None` without a selection.
    pub filtered_min: Option<f64>,
    pub filtered_max: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListResult {
    /// Element `id`s of the page in list order.
    pub ids: Vec<i64>,
    /// Total number of elements in the selection.
    pub total: u64,
    /// Facets in schema property order.
    pub facets: Vec<Facet>,
}

/// What the unfiltered list has: property values or range bounds.
enum Universe {
    /// `(key, label, term)`: term is the index field content.
    Values(Vec<(String, String, String)>),
    Range(Option<f64>, Option<f64>),
}

impl SearchIndex {
    pub fn list(&self, q: &ListQuery<'_>) -> Result<ListResult, SearchError> {
        let searcher = self.reader.searcher();
        let defs: Vec<&FacetDef> = self
            .fields
            .facets
            .get(q.schema.code())
            .map(|d| d.iter().collect())
            .unwrap_or_default();
        let base = self.base_clauses(q);

        let all = run_aggs(&searcher, &base, &defs)?;
        let universe: Vec<Universe> = defs.iter().map(|d| universe(d, &all)).collect();
        let clauses: Vec<Option<Box<dyn Query>>> = defs
            .iter()
            .zip(&universe)
            .map(|(d, u)| clause(d, u, q.filter))
            .collect();
        let with = |skip: Option<usize>| -> Clauses {
            let mut out = dup(&base);
            for (i, c) in clauses.iter().enumerate() {
                if let (Some(c), true) = (c, Some(i) != skip) {
                    out.push((Occur::Must, c.box_clone()));
                }
            }
            out
        };

        // The main selection; counts and bounds of properties without a selection come from it.
        let free: Vec<&FacetDef> = defs
            .iter()
            .zip(&clauses)
            .filter(|(_, c)| c.is_none())
            .map(|(d, _)| *d)
            .collect();
        let narrowed = clauses.iter().any(Option::is_some);
        let top = TopDocs::with_limit(q.limit.max(1))
            .and_offset(q.offset)
            .custom_score(Order);
        let collector = AggregationCollector::from_aggs(
            aggregations(&free)?,
            AggregationLimitsGuard::default(),
        );
        let (total, docs, aggs) =
            searcher.search(&BooleanQuery::new(with(None)), &(Count, top, collector))?;
        let mut counts = serde_json::to_value(aggs)?;

        // Properties with a selection: counts and bounds ignoring their own selection.
        for (i, def) in defs.iter().enumerate() {
            if clauses[i].is_some() {
                let own = run_aggs(&searcher, &with(Some(i)), &[def])?;
                if let (Some(map), Some(v)) = (counts.as_object_mut(), own.get(&def.code)) {
                    map.insert(def.code.clone(), v.clone());
                }
            }
        }

        let facets = defs
            .iter()
            .zip(universe)
            .map(|(d, u)| facet(q.schema, d, u, &counts, q.filter, narrowed))
            .collect();
        let mut ids: Vec<i64> = docs.into_iter().map(|(key, _)| key.2).collect();
        ids.truncate(q.limit);
        Ok(ListResult {
            ids,
            total: total as u64,
            facets,
        })
    }

    fn base_clauses(&self, q: &ListQuery<'_>) -> Clauses {
        let f = &self.fields;
        let term =
            |t: Term| -> Box<dyn Query> { Box::new(TermQuery::new(t, IndexRecordOption::Basic)) };
        let mut out = vec![
            (Occur::Must, term(Term::from_field_text(f.kind, "element"))),
            (
                Occur::Must,
                term(Term::from_field_text(f.iblock, q.schema.code())),
            ),
            (Occur::Must, self.active_at(q.now)),
        ];
        if let Some(section) = q.section {
            out.push((Occur::Must, term(Term::from_field_i64(f.sections, section))));
        }
        out
    }
}

fn dup(clauses: &Clauses) -> Clauses {
    clauses.iter().map(|(o, q)| (*o, q.box_clone())).collect()
}

fn aggregations(defs: &[&FacetDef]) -> Result<Aggregations, SearchError> {
    let mut map = Map::new();
    for def in defs {
        let agg = match def.kind {
            FacetKind::Values => {
                json!({ "terms": { "field": def.field_name, "size": MAX_VALUES } })
            }
            FacetKind::Range => json!({ "stats": { "field": def.field_name } }),
        };
        map.insert(def.code.clone(), agg);
    }
    Ok(serde_json::from_value(Value::Object(map))?)
}

fn run_aggs(
    searcher: &Searcher,
    clauses: &Clauses,
    defs: &[&FacetDef],
) -> Result<Value, SearchError> {
    if defs.is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    let collector =
        AggregationCollector::from_aggs(aggregations(defs)?, AggregationLimitsGuard::default());
    let result = searcher.search(&BooleanQuery::new(dup(clauses)), &collector)?;
    Ok(serde_json::to_value(result)?)
}

/// "Field content — document count" pairs from a terms aggregation result.
fn buckets<'a>(aggs: &'a Value, code: &str) -> impl Iterator<Item = (&'a str, u64)> {
    aggs.get(code)
        .and_then(|a| a.get("buckets"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|b| Some((b.get("key")?.as_str()?, b.get("doc_count")?.as_u64()?)))
}

fn universe(def: &FacetDef, all: &Value) -> Universe {
    match def.kind {
        FacetKind::Values => Universe::Values(
            buckets(all, &def.code)
                .filter_map(|(term, _)| {
                    let (key, label) = term.split_once(SEP)?;
                    Some((key.to_owned(), label.to_owned(), term.to_owned()))
                })
                .collect(),
        ),
        FacetKind::Range => {
            let stat = |name: &str| {
                all.get(&def.code)
                    .and_then(|a| a.get(name))
                    .and_then(Value::as_f64)
            };
            Universe::Range(stat("min"), stat("max"))
        }
    }
}

/// Selection condition on a property; `None` means nothing is selected for it.
fn clause(def: &FacetDef, universe: &Universe, filter: &FilterSpec) -> Option<Box<dyn Query>> {
    match (filter.items.get(&def.code)?, universe) {
        (Selection::Values(keys), Universe::Values(known)) => {
            let terms: Vec<Term> = known
                .iter()
                .filter(|(key, _, _)| keys.contains(key))
                .map(|(_, _, term)| Term::from_field_text(def.field, term))
                .collect();
            if terms.is_empty() {
                // The list has no such values, so the selection is empty.
                Some(Box::new(EmptyQuery))
            } else {
                Some(Box::new(TermSetQuery::new(terms)))
            }
        }
        (Selection::Range { from, to }, Universe::Range(..)) => {
            let bound = |v: &Option<f64>| match v {
                Some(v) => Bound::Included(Term::from_field_f64(def.field, *v)),
                None => Bound::Unbounded,
            };
            if from.is_none() && to.is_none() {
                return None;
            }
            Some(Box::new(RangeQuery::new(bound(from), bound(to))))
        }
        _ => Some(Box::new(EmptyQuery)),
    }
}

fn facet(
    schema: &IblockSchema,
    def: &FacetDef,
    universe: Universe,
    counts: &Value,
    filter: &FilterSpec,
    narrowed: bool,
) -> Facet {
    let selection = filter.items.get(&def.code);
    let mut out = Facet {
        code: def.code.clone(),
        name: def.name.clone(),
        kind: "values",
        values: Vec::new(),
        min: None,
        max: None,
        from: None,
        to: None,
        filtered_min: None,
        filtered_max: None,
    };
    match universe {
        Universe::Values(known) => {
            let counted: HashMap<&str, u64> = buckets(counts, &def.code).collect();
            let selected = match selection {
                Some(Selection::Values(keys)) => keys.as_slice(),
                _ => &[],
            };
            out.values = known
                .into_iter()
                .map(|(key, label, term)| {
                    let count = counted.get(term.as_str()).copied().unwrap_or(0);
                    FacetValue {
                        count,
                        selected: selected.contains(&key),
                        disabled: count == 0,
                        key,
                        label,
                    }
                })
                .collect();
            sort_values(schema, def, &mut out.values);
        }
        Universe::Range(min, max) => {
            out.kind = "range";
            out.min = min;
            out.max = max;
            if narrowed {
                let stat = |name: &str| {
                    counts
                        .get(&def.code)
                        .and_then(|a| a.get(name))
                        .and_then(Value::as_f64)
                };
                out.filtered_min = stat("min");
                out.filtered_max = stat("max");
            }
            if let Some(Selection::Range { from, to }) = selection {
                out.from = *from;
                out.to = *to;
            }
        }
    }
    out
}

/// List values in schema order, "yes" before "no", the rest alphabetically.
fn sort_values(schema: &IblockSchema, def: &FacetDef, values: &mut [FacetValue]) {
    match def.property_type {
        PropertyType::Enum => {
            let order = schema
                .property(&def.code)
                .map(|p| p.values.clone())
                .unwrap_or_default();
            values.sort_by_key(|v| {
                let at = order.iter().position(|o| *o == v.label);
                (at.unwrap_or(usize::MAX), v.label.to_lowercase())
            });
        }
        PropertyType::Bool => values.sort_by_key(|v| v.key != "y"),
        _ => values.sort_by_key(|v| v.label.to_lowercase()),
    }
}
