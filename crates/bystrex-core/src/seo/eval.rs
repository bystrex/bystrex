//! Formula evaluation. A formula's value is a list of strings; at the top level
//! it is joined with a space. `None` means the evaluation failed (like an exception
//! in the previous system): the whole template gives an empty string.

use serde_json::Value;

use super::parse::{Arg, Attr, Entity, FieldRef, Formula};
use super::{SeoData, SeoEntity};
use crate::translit::{translit, Translit};

pub(super) fn formula(f: &Formula, data: &SeoData<'_>) -> Option<Vec<String>> {
    match f {
        Formula::Empty => Some(Vec::new()),
        Formula::Field(field) => Some(field_values(field, data)),
        Formula::Call(name, args) => {
            let values = args
                .iter()
                .map(|a| arg(a, data))
                .collect::<Option<Vec<_>>>()?;
            call(name, values)
        }
    }
}

fn arg(a: &Arg, data: &SeoData<'_>) -> Option<Vec<String>> {
    Some(match a {
        Arg::Formula(f) => formula(f, data)?,
        Arg::Field(field) => field_values(field, data),
        Arg::Str(s) | Arg::Num(s) => vec![s.clone()],
    })
}

fn non_empty(s: &str) -> Vec<String> {
    if s.is_empty() {
        Vec::new()
    } else {
        vec![s.to_owned()]
    }
}

fn field_values(field: &FieldRef, data: &SeoData<'_>) -> Vec<String> {
    let entity = |e: Entity| -> Option<&SeoEntity<'_>> {
        match e {
            Entity::This => Some(&data.this),
            Entity::Parent => data.parent.as_ref(),
            Entity::Iblock => Some(&data.iblock),
        }
    };
    match field {
        FieldRef::Attr(e, attr) => entity(*e).map_or_else(Vec::new, |e| {
            non_empty(match attr {
                Attr::Name => e.name,
                Attr::Code => e.code,
                Attr::PreviewText => e.preview_text,
                Attr::DetailText => e.detail_text,
            })
        }),
        FieldRef::Sections => data.sections.iter().map(|s| (*s).to_owned()).collect(),
        FieldRef::Property(code) => data
            .props
            .and_then(|props| props.iter().find(|(k, _)| k.eq_ignore_ascii_case(code)))
            .map(|(_, v)| json_values(v))
            .unwrap_or_default(),
        FieldRef::Unknown => Vec::new(),
    }
}

fn json_values(value: &Value) -> Vec<String> {
    match value {
        Value::Null => Vec::new(),
        Value::String(s) => non_empty(s),
        Value::Array(items) => items.iter().flat_map(json_values).collect(),
        other => vec![other.to_string()],
    }
}

fn call(name: &str, mut args: Vec<Vec<String>>) -> Option<Vec<String>> {
    let joined = |args: &[Vec<String>]| args.concat().join(" ");
    let text_fn: Option<fn(&str) -> String> = match name {
        "lower" => Some(str::to_lowercase),
        "upper" => Some(str::to_uppercase),
        "ucfirst" => Some(ucfirst),
        "ucwords" => Some(ucwords),
        "striptags" => Some(strip_tags),
        "translit" => Some(|s| translit(s, &Translit::seo(""))),
        _ => None,
    };
    if let Some(f) = text_fn {
        return Some(non_empty(&f(&joined(&args))));
    }
    Some(match name {
        "concat" => {
            if args.len() < 2 {
                return Some(Vec::new());
            }
            let sep = args.pop().unwrap_or_default().concat();
            let items: Vec<String> = args
                .concat()
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect();
            non_empty(&items.join(&sep))
        }
        "limit" | "contrast" => {
            if args.len() < 3 {
                return Some(Vec::new());
            }
            let n_arg = args.pop().unwrap_or_default().concat();
            let n: usize = n_arg.trim().parse().ok()?;
            let delims: Vec<char> = args.pop().unwrap_or_default().concat().chars().collect();
            let text = joined(&args);
            if name == "limit" {
                split_runs(&text, &delims)
                    .into_iter()
                    .take(n)
                    .map(str::to_owned)
                    .collect()
            } else {
                contrast(&strip_tags(&text), &delims, n)
            }
        }
        "min" | "max" => {
            let values = args.concat();
            let mut best: Option<(f64, &String)> = None;
            for v in &values {
                let key = numeric(v);
                let better = match best {
                    None => true,
                    Some((b, _)) if name == "min" => key < b,
                    Some((b, _)) => key > b,
                };
                if better {
                    best = Some((key, v));
                }
            }
            best.map(|(_, v)| v.clone()).into_iter().collect()
        }
        "distinct" => {
            let mut out: Vec<String> = Vec::new();
            for v in args.concat() {
                if !out.contains(&v) {
                    out.push(v);
                }
            }
            out
        }
        _ => Vec::new(),
    })
}

fn ucfirst(s: &str) -> String {
    let mut chars = s.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// A capital letter at the start and after a space, hyphen, "«" and "(".
fn ucwords(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut boundary = true;
    for c in s.chars() {
        if boundary {
            out.extend(c.to_uppercase());
        } else {
            out.push(c);
        }
        boundary = c.is_whitespace() || matches!(c, '-' | '«' | '(');
    }
    out
}

/// Strips tags; entities, `<script>` content and spaces stay as they are.
fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// Pieces between runs of separator characters; a separator at the start gives an empty piece.
fn split_runs<'a>(text: &'a str, delims: &[char]) -> Vec<&'a str> {
    if delims.is_empty() {
        return vec![text];
    }
    let mut out = Vec::new();
    let mut start = 0;
    let mut in_run = false;
    for (i, c) in text.char_indices() {
        let is_delim = delims.contains(&c);
        if is_delim && !in_run {
            out.push(&text[start..i]);
            in_run = true;
        } else if !is_delim && in_run {
            start = i;
            in_run = false;
        }
    }
    out.push(if in_run { "" } else { &text[start..] });
    out
}

/// The most frequent pieces of two characters or more; on equal frequency, by first appearance.
fn contrast(text: &str, delims: &[char], n: usize) -> Vec<String> {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for piece in split_runs(text, delims) {
        if piece.chars().count() < 2 {
            continue;
        }
        match counts.iter_mut().find(|(p, _)| *p == piece) {
            Some((_, n)) => *n += 1,
            None => counts.push((piece, 1)),
        }
    }
    counts.sort_by_key(|a| std::cmp::Reverse(a.1));
    counts
        .into_iter()
        .take(n)
        .map(|(p, _)| p.to_owned())
        .collect()
}

/// A number from a string for `min`/`max`: only digits and dots, `&#NNN;` entities are removed.
fn numeric(s: &str) -> f64 {
    let mut clean = String::new();
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if let Some(after) = rest.strip_prefix("&#") {
            let digits = after.bytes().take_while(u8::is_ascii_digit).count();
            if digits > 0 && after[digits..].starts_with(';') {
                rest = &after[digits + 1..];
                continue;
            }
        }
        if c.is_ascii_digit() || c == '.' {
            clean.push(c);
        }
        rest = &rest[c.len_utf8()..];
    }
    // As when casting a string to a number: the longest number at the start is taken.
    let mut end = 0;
    let mut dot = false;
    for (i, c) in clean.char_indices() {
        if c == '.' {
            if dot {
                break;
            }
            dot = true;
        }
        end = i + 1;
    }
    clean[..end].parse().unwrap_or(0.0)
}
