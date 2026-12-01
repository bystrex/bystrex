//! Checking an element against a condition tree.
//!
//! Negation, as in Bitrix: an element passes if it has no values or
//! at least one value does not match. Several conditions on the same
//! multiple property in one group refer to the same value.

use serde_json::Value;

use super::collate::{cmp, contains, key, like};
use super::fields::field_val;
use super::filter::{Access, Leaf, Node, PropRef, Target, Test};
use super::model::{prop_text, prop_val, raw_values, Ctx, Element};
use super::value::{leading_num, stored_date, Val};

/// Target values of an element. `pick` is the index of a multiple property value.
pub(crate) fn values(ctx: &Ctx, el: &Element, target: &Target, pick: Option<usize>) -> Vec<Val> {
    match target {
        Target::Field(f) => field_val(ctx, el, *f).into_iter().collect(),
        Target::Prop(p) => prop_raw(ctx, el, p, pick)
            .into_iter()
            .flat_map(|raw| item_vals(ctx, el, p, raw))
            .collect(),
    }
}

pub(crate) fn prop_raw<'a>(
    ctx: &Ctx,
    el: &'a Element,
    p: &PropRef,
    pick: Option<usize>,
) -> Vec<&'a Value> {
    let Some(schema) = ctx.prop(el.item.iblock_id, &p.code) else {
        return Vec::new();
    };
    let all = raw_values(el, &schema.code);
    match pick {
        Some(n) => all.skip(n).take(1).collect(),
        None => all.collect(),
    }
}

fn item_vals(ctx: &Ctx, el: &Element, p: &PropRef, raw: &Value) -> Vec<Val> {
    let Some(schema) = ctx.prop(el.item.iblock_id, &p.code) else {
        return Vec::new();
    };
    match &p.access {
        Access::Raw => prop_val(schema, raw).into_iter().collect(),
        Access::EnumText => vec![Val::Text(prop_text(schema, raw))],
        Access::Link(f) => super::value::int(raw)
            .and_then(|id| ctx.linked(id))
            .and_then(|linked| field_val(ctx, linked, *f))
            .into_iter()
            .collect(),
    }
}

fn num_text(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        n.to_string()
    }
}

/// Whether one value matches the condition.
fn test_val(test: &Test, val: &Val) -> bool {
    match (test, val) {
        (Test::NumAny(_) | Test::NumCmp(..) | Test::Between(..), Val::Text(t)) => {
            test_val(test, &Val::Num(leading_num(t)))
        }
        (Test::NumAny(list), Val::Num(x)) => list.contains(x),
        (Test::NumCmp(c, v), Val::Num(x)) => x.partial_cmp(v).is_some_and(|o| c.holds(o)),
        (Test::Between(a, b), Val::Num(x)) => a <= x && x <= b,
        (_, Val::Num(x)) => test_val(test, &Val::Text(num_text(*x))),
        (Test::Mask(masks), Val::Text(t)) => {
            let k = key(t);
            masks.iter().any(|m| like(&k, m))
        }
        (Test::Equal(keys), Val::Text(t)) => keys.contains(&key(t)),
        (Test::Contains(keys), Val::Text(t)) => {
            let k = key(t);
            keys.iter().any(|n| contains(&k, n))
        }
        (Test::Logic(expr), Val::Text(t)) => expr.eval(&key(t)),
        (Test::TextCmp(c, v), Val::Text(t)) => c.holds(cmp(&key(t), v)),
        _ => false,
    }
}

fn date(text: Option<&str>) -> Option<f64> {
    text.and_then(stored_date).map(|s| s as f64)
}

fn leaf(ctx: &Ctx, el: &Element, leaf: &Leaf) -> bool {
    let negate = leaf.negate;
    let item = &el.item;
    let bound = &el.sections;
    match &leaf.test {
        Test::ActiveDate => {
            let now = ctx.now as f64;
            let started = date(item.active_from.as_deref()).is_none_or(|f| f <= now);
            let running = date(item.active_to.as_deref()).is_none_or(|t| t >= now);
            (started && running) != negate
        }
        Test::ActiveFrom(at) => match date(item.active_from.as_deref()) {
            None => !negate,
            Some(from) => (from >= *at) != negate,
        },
        Test::ActiveTo(at) => match date(item.active_to.as_deref()) {
            None => !negate,
            Some(to) => (to <= *at) != negate,
        },
        Test::Sections { ids, none } => {
            if bound.is_empty() {
                *none != negate
            } else if negate {
                bound.iter().any(|s| !ids.contains(s))
            } else {
                bound.iter().any(|s| ids.contains(s))
            }
        }
        Test::SectionActive { global } => {
            let active = bound.iter().any(|s| {
                if *global {
                    ctx.globally_active(*s)
                } else {
                    ctx.sections.get(s).is_some_and(|x| x.active)
                }
            });
            active != negate
        }
        test => {
            let Some(target) = &leaf.target else {
                return true;
            };
            let vals = values(ctx, el, target, None);
            match test {
                Test::Empty => vals.is_empty() != negate,
                _ if negate => vals.is_empty() || vals.iter().any(|v| !test_val(test, v)),
                _ => vals.iter().any(|v| test_val(test, v)),
            }
        }
    }
}

/// The condition refers to a multiple property value (not to the element).
fn per_value(leaf: &Leaf) -> Option<&PropRef> {
    match (&leaf.target, &leaf.test) {
        (_, Test::Empty) => None,
        (Some(Target::Prop(p)), _) if p.multiple && !leaf.negate => Some(p),
        _ => None,
    }
}

fn all(ctx: &Ctx, el: &Element, nodes: &[Node]) -> bool {
    let mut groups: Vec<(&str, Vec<&Leaf>)> = Vec::new();
    for node in nodes {
        if let Node::Leaf(l) = node {
            if let Some(p) = per_value(l) {
                match groups.iter_mut().find(|(code, _)| *code == p.code) {
                    Some((_, list)) => list.push(l),
                    None => groups.push((&p.code, vec![l])),
                }
                continue;
            }
        }
        if !matches(ctx, el, node) {
            return false;
        }
    }
    groups.iter().all(|(_, leaves)| {
        let count = match leaves.first().and_then(|l| l.target.as_ref()) {
            Some(Target::Prop(p)) => prop_raw(ctx, el, p, None).len(),
            _ => 0,
        };
        (0..count).any(|n| {
            leaves.iter().all(|l| {
                l.target.as_ref().is_some_and(|t| {
                    values(ctx, el, t, Some(n))
                        .iter()
                        .any(|v| test_val(&l.test, v))
                })
            })
        })
    })
}

pub(crate) fn matches(ctx: &Ctx, el: &Element, node: &Node) -> bool {
    match node {
        Node::All(nodes) => all(ctx, el, nodes),
        Node::Any(nodes) => nodes.is_empty() || nodes.iter().any(|n| matches(ctx, el, n)),
        Node::Leaf(l) => leaf(ctx, el, l),
    }
}
