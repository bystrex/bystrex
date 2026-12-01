//! PHP expressions → Jinja expressions with PHP semantics where they differ:
//! truthiness (`"0"` is false) via the `bx_truthy` test, loose comparison with an empty
//! string via the `bx_str` filter, `isset` by checking every path level.

use std::collections::HashMap;

use crate::ast::{Expr, Part};
use crate::cond::{compare, neg};

/// The expression is not translated; the text says what exactly.
#[derive(Debug)]
pub struct Unsupported(pub String);

pub type R = Result<String, Unsupported>;

pub(crate) fn no<T>(what: impl Into<String>) -> Result<T, Unsupported> {
    Err(Unsupported(what.into()))
}

/// Where a template variable comes from: `arResult` (keys without `~` are already escaped),
/// `arParams` (first-level keys and the strings in their arrays are escaped)
/// or another source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Origin {
    Result,
    /// A value at this path depth from `arParams`: trusted only up to depth 2.
    Params(usize),
    Other,
}

/// Jinja words that cannot be used as a variable name.
const RESERVED: &[&str] = &[
    "loop",
    "true",
    "false",
    "none",
    "and",
    "or",
    "not",
    "in",
    "is",
    "if",
    "else",
    "elif",
    "for",
    "set",
    "block",
    "self",
    "super",
    "caller",
    "varargs",
    "kwargs",
    "namespace",
    "with",
    "True",
    "False",
    "None",
    "range",
    "dict",
    "debug",
];

/// Constants of the previous system available in the page context.
const CONSTS: &[(&str, &str)] = &[
    ("SITE_DIR", "site.dir"),
    ("SITE_ID", "site.id"),
    ("LANGUAGE_ID", "site.lang"),
    ("SITE_TEMPLATE_PATH", "SITE_TEMPLATE_PATH"),
    // Bystrex serves pages only in UTF-8.
    ("LANG_CHARSET", "\"UTF-8\""),
];

/// A Jinja string literal.
pub fn lit(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// PHP variable name in Jinja.
pub fn name(var: &str) -> String {
    if RESERVED.contains(&var) {
        format!("{var}_")
    } else {
        var.to_owned()
    }
}

/// `$_GET`, `$_REQUEST`: page address parameters.
fn is_request(var: &str) -> bool {
    var == "_GET" || var == "_REQUEST"
}

fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !RESERVED.contains(&s)
}

/// Strips outer parentheses if they enclose the whole expression.
pub fn bare(s: String) -> String {
    let Some(inner) = s.strip_prefix('(').and_then(|r| r.strip_suffix(')')) else {
        return s;
    };
    let mut depth = 0i32;
    let mut quote = false;
    let mut escaped = false;
    for c in inner.chars() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quote => escaped = true,
            '"' => quote = !quote,
            '(' if !quote => depth += 1,
            ')' if !quote => {
                depth -= 1;
                if depth < 0 {
                    return s;
                }
            }
            _ => {}
        }
    }
    inner.to_owned()
}

pub struct Scope {
    pub vars: HashMap<String, Origin>,
}

impl Scope {
    pub fn new() -> Self {
        let mut vars = HashMap::new();
        vars.insert("arResult".to_owned(), Origin::Result);
        vars.insert("arParams".to_owned(), Origin::Params(0));
        vars.insert("templateFolder".to_owned(), Origin::Other);
        Scope { vars }
    }

    /// Path `$a["K"][0]` → `a.K[0]`.
    pub fn path(&self, e: &Expr) -> R {
        match e {
            Expr::Var(v) if self.vars.contains_key(v) => Ok(name(v)),
            // Address parameters: `$_REQUEST["ID"]` → `request.get.ID`.
            Expr::Var(v) if is_request(v) => Ok("request.get".to_owned()),
            Expr::Var(v) => no(format!("variable ${v}")),
            Expr::Index(base, Some(key)) => {
                let base = self.path(base)?;
                Ok(match &**key {
                    Expr::Str(k) if is_ident(k) => format!("{base}.{k}"),
                    Expr::Str(k) if !k.is_empty() && k.chars().all(|c| c.is_ascii_digit()) => {
                        format!("{base}[{k}]")
                    }
                    Expr::Str(k) => format!("{base}[{}]", lit(k)),
                    key => format!("{base}[{}]", bare(self.value(key)?)),
                })
            }
            Expr::Index(_, None) => no("appending to an array `[]`"),
            Expr::Prop(_, p) => no(format!("object property ->{p}")),
            _ => no("a complex expression instead of a path"),
        }
    }

    pub fn value(&self, e: &Expr) -> R {
        Ok(match e {
            // No parameter gives an empty string, as in the previous system.
            Expr::Index(base, Some(_)) if matches!(&**base, Expr::Var(v) if is_request(v)) => {
                format!("({}|default(\"\"))", self.path(e)?)
            }
            Expr::Var(_) | Expr::Index(..) | Expr::Prop(..) => self.path(e)?,
            Expr::Str(s) => lit(s),
            Expr::Num(n) if n.parse::<f64>().is_ok() => n.clone(),
            Expr::Num(n) => return no(format!("number {n}")),
            Expr::Const(c) => match c.as_str() {
                "true" | "false" => c.clone(),
                "null" => "none".to_owned(),
                c => match CONSTS.iter().find(|(k, _)| *k == c) {
                    Some((_, v)) => (*v).to_owned(),
                    None => return no(format!("constant {c}")),
                },
            },
            Expr::Interp(parts) => {
                let mut out = Vec::new();
                for part in parts {
                    out.push(match part {
                        Part::Lit(s) => lit(s),
                        Part::Expr(e) => self.value(e)?,
                    });
                }
                format!("({})", out.join(" ~ "))
            }
            Expr::Binary(".", a, b) => format!("({} ~ {})", self.value(a)?, self.value(b)?),
            Expr::Binary(op @ ("+" | "-" | "*" | "/" | "%" | "**"), a, b) => {
                format!("({} {op} {})", self.value(a)?, self.value(b)?)
            }
            Expr::Binary("??", a, b) => {
                format!(
                    "({} if {} else {})",
                    self.path(a)?,
                    self.isset(a)?,
                    self.value(b)?
                )
            }
            Expr::Binary(op, a, b) if compare(op) => self.compare(op, a, b)?,
            Expr::Binary("&&" | "and" | "||" | "or", ..) | Expr::Unary("!", _) => self.cond(e)?,
            Expr::Unary("-", x) => format!("-{}", self.value(x)?),
            Expr::Ternary(c, Some(t), f) => format!(
                "({} if {} else {})",
                self.value(t)?,
                bare(self.cond(c)?),
                self.value(f)?
            ),
            Expr::Ternary(c, None, f) => {
                let v = self.value(c)?;
                format!("({v} if {v} is bx_truthy else {})", self.value(f)?)
            }
            Expr::Isset(items) => {
                let checks: Result<Vec<_>, _> =
                    items.iter().map(|i| self.isset(i).map(bare)).collect();
                format!("({})", checks?.join(" and "))
            }
            Expr::Empty(x) => neg(&self.filled(x)?),
            Expr::Cast(kind, x) => {
                let v = self.value(x)?;
                match kind.as_str() {
                    "int" | "integer" => format!("({v}|int)"),
                    "float" | "double" => format!("({v}|float)"),
                    "string" => format!("({v}|bx_str)"),
                    "bool" | "boolean" => format!("({v} is bx_truthy)"),
                    _ => return no(format!("cast ({kind})")),
                }
            }
            Expr::Array(items) => self.array(items)?,
            Expr::Call(f, args) => self.call(f, args)?,
            Expr::Static(class, m, args) => self.static_call(class, m, args)?,
            Expr::Method(obj, m, args) => self.method(obj, m, args)?,
            Expr::Assign(..) => return no("assignment inside an expression"),
            Expr::ClassConst(c, k) => return no(format!("constant {c}::{k}")),
            Expr::Binary(op, ..) | Expr::Unary(op, _) => return no(format!("operator {op}")),
        })
    }

    fn array(&self, items: &[(Option<Expr>, Expr)]) -> R {
        if items.iter().all(|(k, _)| k.is_none()) {
            let values: Result<Vec<_>, _> = items.iter().map(|(_, v)| self.value(v)).collect();
            return Ok(format!("[{}]", values?.join(", ")));
        }
        let mut out = Vec::new();
        for (key, v) in items {
            let key = match key {
                Some(Expr::Str(k)) => lit(k),
                Some(Expr::Num(n)) => lit(n),
                _ => return no("an array with mixed keys"),
            };
            out.push(format!("{key}: {}", self.value(v)?));
        }
        Ok(format!("{{{}}}", out.join(", ")))
    }
}

impl Default for Scope {
    fn default() -> Self {
        Self::new()
    }
}
