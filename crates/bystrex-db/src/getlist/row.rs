//! Result row shape: columns from `select` and sort
//! fields, property keys, the row "for the template" and grouping.

use std::collections::HashMap;

use bystrex_core::compat::text::{escape_ex, text_to_html};
use bystrex_core::schema::PropertyType;
use serde_json::{Map, Value};

use super::eval::prop_raw;
use super::filter::{prop_ref, strip_property, Access, PropRef, Target};
use super::full::{self, FULL};
use super::model::{prop_text, Ctx};
use super::order::{Key, OrderBy, Row};
use super::value::{int, num, text};

#[derive(Debug, Clone)]
pub(crate) enum Col {
    Full(&'static str),
    /// `PROPERTY_<CODE>`: keys `<name>_VALUE` and service ones.
    Prop {
        name: String,
        p: PropRef,
    },
    /// `PROPERTY_<CODE>.<FIELD>`: key `<name>_<FIELD>`.
    Link {
        name: String,
        p: PropRef,
        field: &'static str,
    },
}

impl Col {
    fn id(&self) -> String {
        match self {
            Col::Full(k) => (*k).to_owned(),
            Col::Prop { name, .. } => name.clone(),
            Col::Link { name, field, .. } => format!("{name}_{field}"),
        }
    }

    pub fn prop(&self) -> Option<&PropRef> {
        match self {
            Col::Full(_) => None,
            Col::Prop { p, .. } | Col::Link { p, .. } => Some(p),
        }
    }
}

fn full_key(name: &str) -> Option<&'static str> {
    FULL.iter().copied().find(|k| *k == name)
}

fn column(ctx: &Ctx, scope: &[i64], name: &str) -> Vec<Col> {
    let upper = name.to_uppercase();
    if upper == "*" {
        return FULL.iter().map(|k| Col::Full(k)).collect();
    }
    if let Some(k) = full_key(&upper) {
        return vec![Col::Full(k)];
    }
    let Some(rest) = strip_property(&upper) else {
        return Vec::new();
    };
    let Some(p) = prop_ref(ctx, scope, rest) else {
        return Vec::new();
    };
    let head = rest.split('.').next().unwrap_or(rest);
    let name = format!("PROPERTY_{head}");
    match &p.access {
        Access::Raw => vec![Col::Prop { name, p }],
        Access::Link(_) => rest
            .split_once('.')
            .and_then(|(_, f)| full_key(f))
            .map(|field| Col::Link { name, p, field })
            .into_iter()
            .collect(),
        Access::EnumText => Vec::new(),
    }
}

/// Row columns: `select` (empty means all fields), then sort fields.
pub(crate) fn columns(ctx: &Ctx, scope: &[i64], select: &[String], order: &[OrderBy]) -> Vec<Col> {
    let mut cols: Vec<Col> = if select.is_empty() {
        FULL.iter().map(|k| Col::Full(k)).collect()
    } else {
        select.iter().flat_map(|s| column(ctx, scope, s)).collect()
    };
    for by in order {
        let extra = match &by.key {
            Key::Target(Target::Field(f)) => full_key(f.row_key()).map(Col::Full),
            Key::IdList(_) => Some(Col::Full("ID")),
            Key::Target(Target::Prop(p)) | Key::PropSort(p) => match &p.access {
                Access::Raw => Some(Col::Prop {
                    name: format!("PROPERTY_{}", p.code.to_uppercase()),
                    p: p.clone(),
                }),
                _ => None,
            },
            Key::Rand => None,
        };
        cols.extend(extra);
    }
    let mut seen = Vec::new();
    cols.retain(|c| {
        let id = c.id();
        let fresh = !seen.contains(&id);
        seen.push(id);
        fresh
    });
    cols
}

fn s(text: String) -> Value {
    Value::String(text)
}

/// A result row. `group` is a grouping row: properties have only `_VALUE`.
pub(crate) fn render(
    ctx: &Ctx,
    row: &Row,
    cols: &[Col],
    group: bool,
    resolved: bool,
) -> Map<String, Value> {
    let el = &ctx.elements[row.el];
    let mut out = Map::new();
    for col in cols {
        match col {
            Col::Full(k) => {
                let v = full::field(ctx, el, k, resolved).unwrap_or(Value::Null);
                out.insert((*k).to_owned(), v);
            }
            Col::Prop { name, p } => {
                let schema = ctx.prop(el.item.iblock_id, &p.code);
                let n = row.pick(&p.code);
                let raw = prop_raw(ctx, el, p, n).into_iter().next();
                let value = match (schema, raw) {
                    (Some(sc), Some(raw)) => s(prop_text(sc, raw)),
                    _ => Value::Null,
                };
                out.insert(format!("{name}_VALUE"), value);
                if group {
                    continue;
                }
                let kind = schema.map(|sc| sc.kind);
                if kind == Some(PropertyType::Enum) {
                    let id = schema
                        .zip(raw)
                        .and_then(|(sc, raw)| match raw {
                            Value::Number(_) => int(raw),
                            _ => sc.value_ids.get(&text(raw)).copied(),
                        })
                        .map_or(Value::Null, |id| s(id.to_string()));
                    out.insert(format!("{name}_ENUM_ID"), id);
                }
                // Values have no IDs of their own in the database: the service ID is element, property, index.
                let value_id = raw.map_or(Value::Null, |_| {
                    s(format!("{}:{}:{}", el.item.id, p.code, n.unwrap_or(0)))
                });
                out.insert(format!("{name}_VALUE_ID"), value_id);
                if kind == Some(PropertyType::Number) {
                    let v = raw.map_or(Value::Null, |raw| s(format!("{:.4}", num(raw))));
                    out.insert(format!("{name}_VALUE_NUM"), v);
                }
            }
            Col::Link { name, p, field } => {
                let linked = prop_raw(ctx, el, p, row.pick(&p.code))
                    .into_iter()
                    .next()
                    .and_then(int)
                    .and_then(|id| ctx.linked(id));
                let v = linked
                    .and_then(|l| full::field(ctx, l, field, resolved))
                    .unwrap_or(Value::Null);
                out.insert(format!("{name}_{field}"), v);
            }
        }
    }
    out
}

/// A row "for the template": `KEY` is selectively escaped (a bare `&` stays),
/// `~KEY` is the original value. A field `X` with a paired `X_TYPE` in the same row:
/// with type `html` it is as is, otherwise "text → HTML".
pub fn template(row: Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for (k, v) in &row {
        let kind = row
            .get(&format!("{k}_TYPE"))
            .map(|t| t.as_str().unwrap_or(""));
        let escaped = match (v, kind) {
            (Value::String(t), Some(kind)) if kind.trim().eq_ignore_ascii_case("html") => {
                Value::String(t.clone())
            }
            (Value::String(t), Some(_)) => Value::String(text_to_html(t)),
            (Value::String(t), None) => Value::String(escape_ex(t)),
            (other, _) => other.clone(),
        };
        out.insert(k.clone(), escaped);
        out.insert(format!("~{k}"), v.clone());
    }
    out
}

/// Grouping: rows with equal column values become one row with `CNT`.
pub(crate) fn group(ctx: &Ctx, rows: &[Row], cols: &[Col]) -> Vec<Map<String, Value>> {
    let mut out: Vec<(Map<String, Value>, u64)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for row in rows {
        let map = render(ctx, row, cols, true, false);
        let key = Value::Object(map.clone()).to_string();
        match index.get(&key) {
            Some(&i) => out[i].1 += 1,
            None => {
                index.insert(key, out.len());
                out.push((map, 1));
            }
        }
    }
    out.into_iter()
        .map(|(mut map, count)| {
            map.insert("CNT".into(), Value::String(count.to_string()));
            map
        })
        .collect()
}
