//! Parsing a Bitrix-style filter into a condition tree.
//! Unknown keys, prefixes and properties are silently skipped.

use bystrex_core::schema::{PropertySchema, PropertyType};
use serde_json::{Map, Value};

use super::collate::{key, mask, Tok};
use super::fields::{Domain, Field};
use super::logic::{self, Expr};
use super::model::{Ctx, Prefilter};
use super::value::{int, num, site_date, text};
use crate::error::DbError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cmp {
    Gt,
    Ge,
    Lt,
    Le,
}

impl Cmp {
    pub fn holds(self, ord: std::cmp::Ordering) -> bool {
        use std::cmp::Ordering::*;
        matches!(
            (self, ord),
            (Cmp::Gt, Greater)
                | (Cmp::Ge, Greater | Equal)
                | (Cmp::Lt, Less)
                | (Cmp::Le, Less | Equal)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Op {
    Plain,
    Eq,
    Substr,
    Logic,
    Cmp(Cmp),
    Between,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Access {
    Raw,
    /// `PROPERTY_<CODE>_VALUE` of a list: the option text.
    EnumText,
    /// `PROPERTY_<CODE>.<FIELD>`: a field of the linked element.
    Link(Field),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PropRef {
    pub code: String,
    pub access: Access,
    pub multiple: bool,
    pub domain: Domain,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Target {
    Field(Field),
    Prop(PropRef),
}

#[derive(Debug, Clone)]
pub(crate) enum Test {
    /// `false`: no value.
    Empty,
    NumAny(Vec<f64>),
    NumCmp(Cmp, f64),
    Between(f64, f64),
    Mask(Vec<Vec<Tok>>),
    Equal(Vec<Vec<u64>>),
    Contains(Vec<Vec<u64>>),
    Logic(Expr),
    TextCmp(Cmp, Vec<u64>),
    ActiveDate,
    ActiveFrom(f64),
    ActiveTo(f64),
    Sections {
        ids: Vec<i64>,
        none: bool,
    },
    SectionActive {
        global: bool,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct Leaf {
    pub target: Option<Target>,
    pub test: Test,
    pub negate: bool,
}

#[derive(Debug, Clone)]
pub(crate) enum Node {
    All(Vec<Node>),
    Any(Vec<Node>),
    Leaf(Leaf),
}

fn split_key(key: &str) -> (bool, Op, &str) {
    if let Some(rest) = key.strip_prefix("!><") {
        return (true, Op::Between, rest);
    }
    if let Some(rest) = key.strip_prefix("><") {
        return (false, Op::Between, rest);
    }
    let (negate, key) = key.strip_prefix('!').map_or((false, key), |r| (true, r));
    const OPS: [(&str, Op); 9] = [
        (">=", Op::Cmp(Cmp::Ge)),
        ("<=", Op::Cmp(Cmp::Le)),
        (">", Op::Cmp(Cmp::Gt)),
        ("<", Op::Cmp(Cmp::Lt)),
        ("=", Op::Eq),
        ("%", Op::Substr),
        ("?", Op::Logic),
        ("@", Op::Unsupported),
        ("*", Op::Unsupported),
    ];
    for (prefix, op) in OPS {
        if let Some(rest) = key.strip_prefix(prefix) {
            return (negate, op, rest);
        }
    }
    (negate, Op::Plain, key)
}

/// Condition values; `None` means the condition is skipped (`null`, `""`, `[]`).
fn items<'a>(key: &str, value: &'a Value) -> Result<Option<Vec<&'a Value>>, DbError> {
    let list: Vec<&Value> = match value {
        Value::Array(list) => {
            if list.iter().any(|v| v.is_array() || v.is_object()) {
                return Err(DbError::InvalidArgument(format!(
                    "filter: value \"{key}\" is a nested list"
                )));
            }
            list.iter().collect()
        }
        Value::Object(_) => return Ok(None),
        v => vec![v],
    };
    let list: Vec<&Value> = list
        .into_iter()
        .filter(|v| !v.is_null() && v.as_str() != Some(""))
        .collect();
    Ok((!list.is_empty()).then_some(list))
}

fn value_test(domain: Domain, op: Op, items: &[&Value]) -> Option<Test> {
    let first = items.first()?;
    match domain {
        Domain::Num | Domain::Date => {
            let nums: Vec<f64> = if domain == Domain::Date {
                items
                    .iter()
                    .map(|v| site_date(&text(v)).map(|s| s as f64))
                    .collect::<Option<_>>()?
            } else {
                items.iter().map(|v| num(v)).collect()
            };
            Some(match op {
                Op::Cmp(c) => Test::NumCmp(c, nums[0]),
                Op::Between if nums.len() == 2 => Test::Between(nums[0], nums[1]),
                Op::Unsupported => return None,
                _ => Test::NumAny(nums),
            })
        }
        Domain::Text | Domain::Flag => {
            let texts = items.iter().map(|v| text(v));
            Some(match op {
                Op::Plain if domain == Domain::Text => {
                    Test::Mask(texts.map(|t| mask(&t)).collect())
                }
                Op::Plain | Op::Eq => Test::Equal(texts.map(|t| key(&t)).collect()),
                Op::Substr => Test::Contains(texts.map(|t| key(&t)).collect()),
                Op::Logic => Test::Logic(logic::parse(&text(first))?),
                Op::Cmp(c) => Test::TextCmp(c, key(&text(first))),
                Op::Between | Op::Unsupported => return None,
            })
        }
    }
}

fn prop_domain(prop: &PropertySchema) -> Domain {
    match prop.kind {
        PropertyType::Number
        | PropertyType::Enum
        | PropertyType::Element
        | PropertyType::Section => Domain::Num,
        _ => Domain::Text,
    }
}

/// Name after `PROPERTY_` → a property within `scope`.
pub(crate) fn prop_ref(ctx: &Ctx, scope: &[i64], name: &str) -> Option<PropRef> {
    let make = |p: &PropertySchema, access: Access, domain: Domain| PropRef {
        code: p.code.clone(),
        access,
        multiple: p.multiple,
        domain,
    };
    if let Some((code, field)) = name.split_once('.') {
        let p = ctx.find_prop(scope, code)?;
        let f = Field::linked(field)?;
        return (p.kind == PropertyType::Element).then(|| make(p, Access::Link(f), f.domain()));
    }
    if let Some(p) = ctx.find_prop(scope, name) {
        return Some(make(p, Access::Raw, prop_domain(p)));
    }
    let base = name.len().checked_sub(6).and_then(|n| {
        let (base, suffix) = (name.get(..n)?, name.get(n..)?);
        suffix.eq_ignore_ascii_case("_VALUE").then_some(base)
    })?;
    let p = ctx.find_prop(scope, base)?;
    (p.kind == PropertyType::Enum).then(|| make(p, Access::EnumText, Domain::Text))
}

/// Name after the `PROPERTY_` prefix (case-insensitive).
pub(crate) fn strip_property(name: &str) -> Option<&str> {
    let head = name.get(..9)?;
    head.eq_ignore_ascii_case("PROPERTY_").then(|| &name[9..])
}

fn is_y(value: Option<&Value>) -> bool {
    value.is_some_and(|v| text(v).eq_ignore_ascii_case("Y"))
}

fn ints(items: &[&Value]) -> Vec<i64> {
    items.iter().filter_map(|v| int(v)).collect()
}

struct Parser<'a> {
    ctx: &'a Ctx,
    scope: Vec<i64>,
}

impl Parser<'_> {
    fn node(&self, map: &Map<String, Value>) -> Result<Node, DbError> {
        let mut out = Vec::new();
        for (key, value) in map {
            if key.bytes().all(|b| b.is_ascii_digit()) {
                if let Value::Object(sub) = value {
                    out.push(self.node(sub)?);
                }
                continue;
            }
            if let Some(leaf) = self.leaf(map, key, value)? {
                out.push(Node::Leaf(leaf));
            }
        }
        let or = map.get("LOGIC").and_then(Value::as_str) == Some("OR");
        Ok(if or { Node::Any(out) } else { Node::All(out) })
    }

    fn leaf(
        &self,
        map: &Map<String, Value>,
        key: &str,
        value: &Value,
    ) -> Result<Option<Leaf>, DbError> {
        let (negate, op, name) = split_key(key);
        let special = |test: Test| Leaf {
            target: None,
            test,
            negate,
        };
        if value == &Value::Bool(false) {
            let target = self.target(name);
            return Ok(target.map(|t| Leaf {
                target: Some(t),
                test: Test::Empty,
                negate,
            }));
        }
        let Some(items) = items(key, value)? else {
            return Ok(None);
        };
        let include = is_y(map.get("INCLUDE_SUBSECTIONS"));
        let leaf = match name {
            "ACTIVE_DATE" => Some(special(Test::ActiveDate)),
            "ACTIVE_FROM" | "ACTIVE_TO" => site_date(&text(items[0])).map(|at| {
                special(if name == "ACTIVE_FROM" {
                    Test::ActiveFrom(at as f64)
                } else {
                    Test::ActiveTo(at as f64)
                })
            }),
            "SECTION_ID" => {
                let ids = ints(&items);
                let none = ids.contains(&0);
                let ids: Vec<i64> = ids.into_iter().filter(|id| *id != 0).collect();
                match (include, none) {
                    (true, true) => None,
                    (true, false) => Some(special(Test::Sections {
                        ids: self.ctx.subtree(&ids),
                        none,
                    })),
                    (false, _) => Some(special(Test::Sections { ids, none })),
                }
            }
            "SECTION_CODE" => {
                let codes: Vec<Vec<u64>> = items.iter().map(|v| key_of(v)).collect();
                let ids: Vec<i64> = (self.ctx.sections.iter())
                    .filter(|(_, s)| codes.contains(&super::collate::key(&s.code)))
                    .map(|(id, _)| *id)
                    .collect();
                let ids = if include { self.ctx.subtree(&ids) } else { ids };
                Some(special(Test::Sections { ids, none: false }))
            }
            "SECTION_ACTIVE" => Some(special(Test::SectionActive { global: false })),
            "SECTION_GLOBAL_ACTIVE" => Some(special(Test::SectionActive { global: true })),
            _ => self.target(name).and_then(|target| {
                let domain = match &target {
                    Target::Field(f) => f.domain(),
                    Target::Prop(p) => p.domain,
                };
                value_test(domain, op, &items).map(|test| Leaf {
                    target: Some(target),
                    test,
                    negate,
                })
            }),
        };
        Ok(leaf)
    }

    fn target(&self, name: &str) -> Option<Target> {
        match strip_property(name) {
            Some(rest) => prop_ref(self.ctx, &self.scope, rest).map(Target::Prop),
            None => Field::filter(name).map(Target::Field),
        }
    }
}

fn key_of(value: &Value) -> Vec<u64> {
    key(&text(value))
}

/// Infoblocks of the top-level filter: properties are looked up by code in them.
pub(crate) fn scope(filter: &Map<String, Value>) -> Option<Vec<i64>> {
    if filter.get("LOGIC").and_then(Value::as_str) == Some("OR") {
        return None;
    }
    let value = filter.get("IBLOCK_ID")?;
    let list: Vec<&Value> = match value {
        Value::Array(items) => items.iter().collect(),
        Value::Number(_) | Value::String(_) => vec![value],
        _ => return None,
    };
    let ids: Vec<i64> = list.iter().filter_map(|v| int(v)).collect();
    (!ids.is_empty() && ids.len() == list.len()).then_some(ids)
}

pub(crate) fn parse(ctx: &Ctx, filter: &Map<String, Value>) -> Result<Node, DbError> {
    let parser = Parser {
        ctx,
        scope: scope(filter).unwrap_or_default(),
    };
    parser.node(filter)
}

/// What of the top-level filter can already be selected in SQL.
pub(crate) fn prefilter(filter: &Map<String, Value>) -> Prefilter {
    if filter.get("LOGIC").and_then(Value::as_str) == Some("OR") {
        return Prefilter::default();
    }
    let ids = match filter.get("ID") {
        Some(Value::Array(items)) if !items.is_empty() => {
            let ids: Vec<i64> = items.iter().filter_map(int).collect();
            (ids.len() == items.len()).then_some(ids)
        }
        Some(v @ (Value::Number(_) | Value::String(_))) if v.as_str() != Some("") => {
            int(v).map(|id| vec![id])
        }
        _ => None,
    };
    let active = match filter.get("ACTIVE").and_then(Value::as_str) {
        Some(s) if s.eq_ignore_ascii_case("Y") => Some(true),
        Some(s) if s.eq_ignore_ascii_case("N") => Some(false),
        _ => None,
    };
    Prefilter {
        iblocks: scope(filter),
        ids,
        active,
    }
}
