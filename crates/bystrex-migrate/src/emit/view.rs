//! Deferred output in a component template: `$this->SetViewTarget("name")` …
//! `$this->EndViewTarget()` → `{% set %}` … `{% endset %}` and
//! `{{ bx_view_add("name", …) }}`; the site template's `ShowViewContent` shows it.
//! As in Bitrix, the next `SetViewTarget` closes the previous one. The pair must
//! be in the same statement list: if an `if` or a loop with `SetViewTarget`/
//! `EndViewTarget` inside lies between them, the boundary depends on a condition, so a `MIGRATE` mark is left.

use super::Emitter;
use crate::ast::{Expr, Kind, Stmt};
use crate::value::{lit, Unsupported};

/// Arguments of `$this->Method(…)` if the statement is such a call.
fn this_call<'a>(stmt: &'a Stmt, method: &str) -> Option<&'a [Expr]> {
    let Kind::Expr(Expr::Method(obj, m, args)) = &stmt.kind else {
        return None;
    };
    let this = matches!(&**obj, Expr::Var(v) if v == "this");
    (this && m.eq_ignore_ascii_case(method)).then_some(args.as_slice())
}

/// Area name and position: `("sidebar")`, `("sidebar", 100)` → `"sidebar"`, `, 100`.
pub(crate) fn view_args(args: &[Expr]) -> Result<(String, String), Unsupported> {
    let (name, pos) = match args {
        [name] => (name, None),
        [name, pos] => (name, Some(pos)),
        _ => return Err(Unsupported("view area: name and position".into())),
    };
    let name = match name {
        Expr::Str(s) if view_name(s) => lit(s),
        _ => return Err(Unsupported("the view area name is not a string".into())),
    };
    let pos = match pos {
        None => String::new(),
        Some(Expr::Num(n)) if n.parse::<i64>().is_ok() => format!(", {n}"),
        Some(_) => return Err(Unsupported("the view area position is not a number".into())),
    };
    Ok((name, pos))
}

/// A name `bx_view_show` accepts: ASCII letters, digits, `_`, `-`, `.`.
fn view_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

impl Emitter {
    /// `stmts[at]` starts a pair: translates it whole and returns the number
    /// of statements consumed. `None` means it does not start a pair.
    pub(super) fn view_target(&mut self, stmts: &[Stmt], at: usize) -> Option<usize> {
        let args = this_call(stmts.get(at)?, "SetViewTarget")?;
        let rest = stmts.get(at + 1..)?;
        let mut close = None;
        for (i, s) in rest.iter().enumerate() {
            if this_call(s, "EndViewTarget").is_some() {
                close = Some((i, 2));
                break;
            }
            if this_call(s, "SetViewTarget").is_some() {
                close = Some((i, 1));
                break;
            }
            if !matches!(s.kind, Kind::Html(_)) && s.src.to_ascii_lowercase().contains("viewtarget")
            {
                return None;
            }
        }
        let (end, taken) = close?;
        let (name, pos) = match view_args(args) {
            Ok(found) => found,
            Err(Unsupported(why)) => {
                self.mark(&stmts[at], &why);
                return Some(1);
            }
        };
        self.views += 1;
        let var = format!("bx_view_{}", self.views);
        self.out.push_str(&format!("{{% set {var} %}}"));
        self.block(&rest[..end]);
        self.out.push_str(&format!(
            "{{% endset %}}{{{{ bx_view_add({name}, {var}{pos}) }}}}"
        ));
        Some(end + taken)
    }
}
