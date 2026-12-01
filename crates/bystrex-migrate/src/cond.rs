//! PHP conditions → Jinja conditions: truthiness by PHP rules, `isset` and
//! `empty` per path level, loose comparisons.

use crate::ast::Expr;
use crate::value::{bare, lit, Scope, Unsupported, R};

impl Scope {
    /// Path levels to check: `a.X`, `a.X.Y`; the root too unless it is
    /// `arResult`/`arParams`, which always exist.
    fn levels(&self, e: &Expr) -> Result<Vec<String>, Unsupported> {
        let mut levels = Vec::new();
        let mut cur = e;
        while let Expr::Index(base, Some(_)) = cur {
            levels.push(self.path(cur)?);
            cur = base;
        }
        match cur {
            Expr::Var(v) if v == "arResult" || v == "arParams" => {}
            _ => levels.push(self.path(cur)?),
        }
        levels.reverse();
        Ok(levels)
    }

    /// `isset` check: every path level is defined and not `null`.
    pub fn isset(&self, e: &Expr) -> R {
        let checks: Vec<String> = self
            .levels(e)?
            .iter()
            .map(|p| format!("{p} is defined and {p} is not none"))
            .collect();
        // `isset($arResult)`: the root always exists.
        if checks.is_empty() {
            return Ok("true".to_owned());
        }
        Ok(format!("({})", checks.join(" and ")))
    }

    /// `!empty(x)`: intermediate levels exist and the value is truthy by PHP rules.
    pub(crate) fn filled(&self, e: &Expr) -> R {
        let Ok(mut levels) = self.levels(e) else {
            return Ok(format!("{} is bx_truthy", self.value(e)?));
        };
        // `!empty($arResult)`: no levels to check, only the value's own truthiness.
        let Some(last) = levels.pop() else {
            return Ok(format!("{} is bx_truthy", self.value(e)?));
        };
        let mut checks: Vec<String> = levels
            .iter()
            .map(|p| format!("{p} is defined and {p} is not none"))
            .collect();
        checks.push(format!("{last} is bx_truthy"));
        Ok(checks.join(" and "))
    }

    /// An expression in a condition: truthiness by PHP rules.
    pub fn cond(&self, e: &Expr) -> R {
        Ok(match e {
            Expr::Binary(op @ ("&&" | "and" | "||" | "or"), a, b) => {
                let op = logic(op);
                let side = |x: &Expr| -> R {
                    let s = self.cond(x)?;
                    // `and` binds tighter than `or`: parentheses are needed only for `or` inside `and`.
                    Ok(match x {
                        Expr::Binary(inner @ ("||" | "or"), ..)
                            if op == "and" && logic(inner) == "or" =>
                        {
                            s
                        }
                        _ => bare(s),
                    })
                };
                format!("({} {op} {})", side(a)?, side(b)?)
            }
            Expr::Unary("!", x) => match &**x {
                Expr::Empty(inner) => self.filled(inner)?,
                x if boolish(x) => neg(&self.cond(x)?),
                x => format!("{} is not bx_truthy", self.value(x)?),
            },
            e if boolish(e) => self.value(e)?,
            e => format!("{} is bx_truthy", self.value(e)?),
        })
    }

    pub(crate) fn compare(&self, op: &str, a: &Expr, b: &Expr) -> R {
        let strict = matches!(op, "===" | "!==");
        let negate = matches!(op, "!=" | "<>" | "!==");
        let null = |e: &Expr| matches!(e, Expr::Const(c) if c == "null");
        let with_null = if null(a) {
            Some(b)
        } else if null(b) {
            Some(a)
        } else {
            None
        };
        if let Some(x) = with_null {
            if strict {
                let p = self.path(x)?;
                let is_null = format!("({p} is not defined or {p} is none)");
                return Ok(if negate {
                    format!("not {is_null}")
                } else {
                    is_null
                });
            }
            let t = format!("{} is bx_truthy", self.value(x)?);
            return Ok(if negate { t } else { format!("not {t}") });
        }
        // Loose `==` with a string: PHP 8 rules (`true == "N"` is true,
        // `null == ""`, `5 == "5.0"`), checked by `bx_eq`.
        if !strict && matches!(op, "==" | "!=" | "<>") {
            let pair = match (a, b) {
                (Expr::Str(_), Expr::Str(_)) => None,
                (x, Expr::Str(text)) | (Expr::Str(text), x) => Some((x, text)),
                _ => None,
            };
            if let Some((x, text)) = pair {
                let not = if op == "==" { "" } else { "not " };
                return Ok(format!("{} is {not}bx_eq({})", self.value(x)?, lit(text)));
            }
        }
        let op = match op {
            "===" => "==",
            "!==" | "<>" => "!=",
            op => op,
        };
        // Loose comparison with an empty or numeric string: `null`, `false` → "".
        let loose = |e: &Expr| {
            !strict && matches!(e, Expr::Str(s) if s.is_empty() || s.parse::<f64>().is_ok())
        };
        let side = |x: &Expr, other: &Expr| -> R {
            let v = self.value(x)?;
            Ok(if loose(other) && !matches!(x, Expr::Str(_)) {
                format!("({v}|bx_str)")
            } else {
                v
            })
        };
        Ok(format!("({} {op} {})", side(a, b)?, side(b, a)?))
    }
}

fn logic(op: &str) -> &'static str {
    if matches!(op, "&&" | "and") {
        "and"
    } else {
        "or"
    }
}

/// `not` before an expression: a compound one goes in parentheses.
pub(crate) fn neg(s: &str) -> String {
    let inner = bare(s.to_owned());
    if inner.contains(' ') {
        format!("not ({inner})")
    } else {
        format!("not {inner}")
    }
}

pub fn compare(op: &str) -> bool {
    matches!(
        op,
        "==" | "!=" | "===" | "!==" | "<>" | "<" | "<=" | ">" | ">="
    )
}

/// The expression is already boolean: PHP truthiness is not needed.
pub fn boolish(e: &Expr) -> bool {
    match e {
        Expr::Binary(op, ..) => compare(op) || matches!(*op, "&&" | "and" | "||" | "or"),
        Expr::Unary("!", _) | Expr::Isset(_) | Expr::Empty(_) => true,
        Expr::Const(c) => c == "true" || c == "false",
        Expr::Cast(kind, _) => kind.starts_with("bool"),
        Expr::Call(f, _) => {
            let f = f.to_ascii_lowercase();
            f.starts_with("is_") || matches!(f.as_str(), "array_key_exists" | "in_array")
        }
        _ => false,
    }
}
