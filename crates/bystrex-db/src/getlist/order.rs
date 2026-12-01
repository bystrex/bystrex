//! Sorting: keys in order, field names case-insensitive,
//! an unknown field means `ID`, an unknown direction means descending.
//! Sorting by and selecting a multiple property multiply rows.

use std::cmp::Ordering;

use bystrex_core::schema::PropertyType;
use serde_json::Value;

use super::collate::key;
use super::eval::{prop_raw, values};
use super::fields::{field_val, Field};
use super::filter::{prop_ref, strip_property, Access, PropRef, Target};
use super::model::{prop_text, Ctx, Element};
use super::value::{int, Val};

#[derive(Debug, Clone)]
pub(crate) enum Key {
    Target(Target),
    /// `PROPERTYSORT_<CODE>`: by the sort of the list option.
    PropSort(PropRef),
    IdList(Vec<i64>),
    Rand,
}

#[derive(Debug, Clone)]
pub(crate) struct OrderBy {
    pub key: Key,
    pub desc: bool,
    pub nulls_first: bool,
}

/// A query row: the element and the selected values of multiple properties.
#[derive(Debug, Clone)]
pub(crate) struct Row {
    pub el: usize,
    pub picks: Vec<(String, usize)>,
}

impl Row {
    pub fn pick(&self, code: &str) -> Option<usize> {
        self.picks.iter().find(|(c, _)| c == code).map(|(_, n)| *n)
    }
}

fn direction(value: &Value) -> (bool, bool) {
    let dir = value.as_str().unwrap_or("").trim().to_ascii_lowercase();
    match dir.as_str() {
        "asc" | "nulls,asc" => (false, true),
        "asc,nulls" => (false, false),
        "desc" | "desc,nulls" => (true, false),
        "nulls,desc" => (true, true),
        _ => (true, false),
    }
}

/// Sort order; `None` means the default `SORT` ascending.
pub(crate) fn parse(ctx: &Ctx, scope: &[i64], order: Option<&Value>) -> Vec<OrderBy> {
    let Some(order) = order else {
        return vec![OrderBy {
            key: Key::Target(Target::Field(Field::Sort)),
            desc: false,
            nulls_first: true,
        }];
    };
    let Value::Object(map) = order else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (name, value) in map {
        let upper = name.to_uppercase();
        let (desc, nulls_first) = direction(value);
        let key = match (upper.as_str(), value) {
            ("ID", Value::Array(list)) => Key::IdList(list.iter().filter_map(int).collect()),
            ("RAND", _) => Key::Rand,
            _ => upper
                .strip_prefix("PROPERTYSORT_")
                .and_then(|code| prop_ref(ctx, scope, code))
                .filter(|p| p.access == Access::Raw)
                .map(Key::PropSort)
                .or_else(|| {
                    strip_property(&upper)
                        .and_then(|rest| prop_ref(ctx, scope, rest))
                        .map(|p| Key::Target(Target::Prop(p)))
                })
                .unwrap_or_else(|| {
                    Key::Target(Target::Field(Field::order(&upper).unwrap_or(Field::Id)))
                }),
        };
        let (desc, nulls_first) = match key {
            Key::IdList(_) => (false, true),
            _ => (desc, nulls_first),
        };
        out.push(OrderBy {
            key,
            desc,
            nulls_first,
        });
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
enum SortVal {
    Null,
    Num(f64),
    Text(Vec<u64>),
}

fn sort_val(val: Option<Val>) -> SortVal {
    match val {
        None => SortVal::Null,
        Some(Val::Num(n)) => SortVal::Num(n),
        Some(Val::Text(t)) if t.is_empty() => SortVal::Null,
        Some(Val::Text(t)) => SortVal::Text(key(&t)),
    }
}

fn row_val(ctx: &Ctx, el: &Element, row: &Row, by: &OrderBy, seed: &mut u64) -> SortVal {
    match &by.key {
        Key::Target(Target::Prop(p)) => {
            let pick = row.pick(&p.code);
            let schema = ctx.prop(el.item.iblock_id, &p.code);
            match (&p.access, schema) {
                (Access::Raw, Some(s)) if s.kind == PropertyType::Enum => {
                    prop_raw(ctx, el, p, pick)
                        .first()
                        .map_or(SortVal::Null, |raw| {
                            sort_val(Some(Val::Text(prop_text(s, raw))))
                        })
                }
                _ => sort_val(
                    values(ctx, el, &Target::Prop(p.clone()), pick)
                        .into_iter()
                        .next(),
                ),
            }
        }
        Key::Target(Target::Field(f)) => sort_val(field_val(ctx, el, *f)),
        Key::PropSort(p) => {
            let Some(schema) = ctx.prop(el.item.iblock_id, &p.code) else {
                return SortVal::Null;
            };
            prop_raw(ctx, el, p, row.pick(&p.code))
                .first()
                .and_then(|raw| {
                    let text = prop_text(schema, raw);
                    schema.values.iter().position(|v| *v == text)
                })
                .map_or(SortVal::Null, |n| SortVal::Num(n as f64))
        }
        Key::IdList(list) => SortVal::Num(
            list.iter()
                .position(|id| *id == el.item.id)
                .map_or(f64::MAX, |n| n as f64),
        ),
        Key::Rand => {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            SortVal::Num((*seed >> 11) as f64)
        }
    }
}

fn compare(a: &SortVal, b: &SortVal, by: &OrderBy) -> Ordering {
    let ord = match (a, b) {
        (SortVal::Null, SortVal::Null) => return Ordering::Equal,
        (SortVal::Null, _) if by.nulls_first => return Ordering::Less,
        (SortVal::Null, _) => return Ordering::Greater,
        (_, SortVal::Null) if by.nulls_first => return Ordering::Greater,
        (_, SortVal::Null) => return Ordering::Less,
        (SortVal::Num(x), SortVal::Num(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        (SortVal::Text(x), SortVal::Text(y)) => x.cmp(y),
        _ => Ordering::Equal,
    };
    if by.desc {
        ord.reverse()
    } else {
        ord
    }
}

/// Element rows: one row per combination of values of the multiple `codes`.
pub(crate) fn expand(ctx: &Ctx, matched: &[usize], codes: &[PropRef]) -> Vec<Row> {
    let mut rows = Vec::with_capacity(matched.len());
    for &el in matched {
        let element = &ctx.elements[el];
        let mut combos: Vec<Vec<(String, usize)>> = vec![Vec::new()];
        for p in codes {
            let count = prop_raw(ctx, element, p, None).len();
            if count == 0
                || !ctx
                    .prop(element.item.iblock_id, &p.code)
                    .is_some_and(|s| s.multiple)
            {
                continue;
            }
            combos = combos
                .into_iter()
                .flat_map(|c| {
                    (0..count).map(move |n| {
                        let mut next = c.clone();
                        next.push((p.code.clone(), n));
                        next
                    })
                })
                .collect();
        }
        rows.extend(combos.into_iter().map(|picks| Row { el, picks }));
    }
    rows
}

/// Sorts rows; with equal keys the order is kept (by ID).
pub(crate) fn sort(ctx: &Ctx, rows: Vec<Row>, order: &[OrderBy]) -> Vec<Row> {
    if order.is_empty() {
        return rows;
    }
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0x9e37_79b9, |d| d.as_nanos() as u64)
        | 1;
    let mut keyed: Vec<(Vec<SortVal>, Row)> = rows
        .into_iter()
        .map(|row| {
            let el = &ctx.elements[row.el];
            let keys = order
                .iter()
                .map(|by| row_val(ctx, el, &row, by, &mut seed))
                .collect();
            (keys, row)
        })
        .collect();
    keyed.sort_by(|(a, _), (b, _)| {
        order
            .iter()
            .zip(a.iter().zip(b))
            .map(|(by, (x, y))| compare(x, y, by))
            .find(|o| *o != Ordering::Equal)
            .unwrap_or(Ordering::Equal)
    });
    keyed.into_iter().map(|(_, row)| row).collect()
}
