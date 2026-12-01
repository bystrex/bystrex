//! Output control: the prolog guard, early `return`, output through
//! `return $strReturn;` and a counter loop `for ($i = A; $i < B; $i++)` →
//! `{% for i in range(A, B) %}`.

use crate::ast::{Expr, Kind, Stmt};
use crate::emit::Emitter;
use crate::value::{bare, name, Origin, Unsupported};

/// The variable the template returns (`return $strReturn;`).
pub(super) fn sink_of(stmts: &[Stmt]) -> Option<(String, bool)> {
    stmts.iter().find_map(|s| match &s.kind {
        Kind::Return(Some(v)) => Some((v.clone(), false)),
        _ => None,
    })
}

/// `if (condition) return;`: the early exit condition.
pub(super) fn early_return(stmt: &Stmt) -> Option<&Expr> {
    match &stmt.kind {
        Kind::If(branches, None)
            if branches.len() == 1
                && matches!(branches[0].1.as_slice(), [s] if matches!(s.kind, Kind::Return(None))) =>
        {
            Some(&branches[0].0)
        }
        _ => None,
    }
}

/// Prolog guard: `if (!defined("B_PROLOG_INCLUDED") …) die();`.
pub(super) fn is_guard(stmt: &Stmt) -> bool {
    let Kind::If(branches, None) = &stmt.kind else {
        return false;
    };
    let stops = |s: &Stmt| match &s.kind {
        Kind::Expr(Expr::Call(f, _)) | Kind::Expr(Expr::Const(f)) => {
            f.eq_ignore_ascii_case("die") || f.eq_ignore_ascii_case("exit")
        }
        _ => false,
    };
    branches.len() == 1
        && stmt.src.contains("B_PROLOG_INCLUDED")
        && !branches[0].1.is_empty()
        && branches[0].1.iter().all(stops)
}

impl Emitter {
    pub(super) fn for_loop(
        &mut self,
        stmt: &Stmt,
        var: &str,
        start: &Expr,
        end: &Expr,
        inclusive: bool,
        body: &[Stmt],
    ) {
        let bounds = self
            .scope
            .value(start)
            .and_then(|a| Ok((bare(a), bare(self.scope.value(end)?))));
        let (from, to) = match bounds {
            Ok(b) => b,
            Err(Unsupported(why)) => {
                // Untranslated bounds give an empty loop, not extra output.
                self.mark(stmt, &format!("for loop: {why}"));
                ("0".to_owned(), "0".to_owned())
            }
        };
        let to = if inclusive { format!("({to}) + 1") } else { to };
        let saved = self.scope.vars.clone();
        self.scope.vars.insert(var.to_owned(), Origin::Other);
        self.out
            .push_str(&format!("{{% for {} in range({from}, {to}) %}}", name(var)));
        self.loops += 1;
        self.block(body);
        self.loops -= 1;
        self.out.push_str("{% endfor %}");
        self.scope.vars = saved;
    }

    /// `$strReturn = "";` at the start emits nothing; `$strReturn .= x` outputs `x`.
    pub(super) fn sink_write(&mut self, op: &str, v: &Expr) -> Result<(), Unsupported> {
        let started = self.sink.as_ref().is_some_and(|s| s.1);
        match (op, v) {
            ("=", Expr::Str(s)) if s.is_empty() && !started => return Ok(()),
            ("=", _) if started => {
                return Err(Unsupported("output to a variable restarted".into()));
            }
            ("=" | ".=", _) => {}
            (op, _) => return Err(Unsupported(format!("assignment {op}"))),
        }
        if let Some(s) = self.sink.as_mut() {
            s.1 = true;
        }
        self.echo(std::slice::from_ref(v))
    }
}
