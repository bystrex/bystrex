//! Counter loop: `for ($i = 0; $i < count($a); $i++)` and the form
//! `for (…): … endfor;`. Other `for` forms are not parsed.

use crate::ast::{Expr, Kind};
use crate::lex::Tok;
use crate::parse::{Fail, PResult, Parser};

impl Parser<'_> {
    pub(super) fn for_stmt(&mut self) -> PResult<Kind> {
        self.bump();
        self.expect("(")?;
        let var = self.var_name()?;
        self.expect("=")?;
        let start = self.expr()?;
        self.expect(";")?;
        let (end, inclusive) = match self.expr()? {
            Expr::Binary(op @ ("<" | "<="), a, b) if matches!(&*a, Expr::Var(v) if *v == var) => {
                (*b, op == "<=")
            }
            _ => return Err(Fail),
        };
        self.expect(";")?;
        self.step(&var)?;
        self.expect(")")?;
        let body = if self.eat(":") {
            let body = self.block(&["endfor"]);
            if !self.eat_kw("endfor") {
                return Err(Fail);
            }
            self.end()?;
            body
        } else {
            self.body()?
        };
        Ok(Kind::For {
            var,
            start,
            end,
            inclusive,
            body,
        })
    }

    /// Step of one: `$i++`, `++$i`, `$i += 1`.
    fn step(&mut self, var: &str) -> PResult<()> {
        let at_var = |p: &Self| matches!(p.peek(), Some(Tok::Var(v)) if v == var);
        if self.eat("++") {
            return if at_var(self) {
                self.bump();
                Ok(())
            } else {
                Err(Fail)
            };
        }
        if !at_var(self) {
            return Err(Fail);
        }
        self.bump();
        if self.eat("++") {
            return Ok(());
        }
        if self.eat("+=") && matches!(self.peek(), Some(Tok::Num(n)) if n == "1") {
            self.bump();
            return Ok(());
        }
        Err(Fail)
    }
}
