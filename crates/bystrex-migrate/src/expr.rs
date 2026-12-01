//! PHP expression parsing: operator precedence, array access,
//! function and method calls, array literals, strings with interpolations.

use crate::ast::{Expr, Part};
use crate::lex::{self, StrPart, Tok};
use crate::parse::{Fail, PResult, Parser};

/// Binary operator: precedence, name, right associativity.
fn binop(tok: &Tok) -> Option<(u8, &'static str, bool)> {
    Some(match tok {
        Tok::Ident(w) => match w.to_ascii_lowercase().as_str() {
            "or" => (1, "or", false),
            "xor" => (2, "xor", false),
            "and" => (3, "and", false),
            "instanceof" => (17, "instanceof", false),
            _ => return None,
        },
        Tok::Punct(p) => match *p {
            "?" => (5, "?", false),
            "??" => (6, "??", true),
            "||" => (7, "||", false),
            "&&" => (8, "&&", false),
            "|" => (9, "|", false),
            "^" => (10, "^", false),
            "&" => (11, "&", false),
            "==" | "!=" | "===" | "!==" | "<>" | "<=>" => (12, *p, false),
            "<" | "<=" | ">" | ">=" => (13, *p, false),
            "." => (14, ".", false),
            "+" | "-" => (15, *p, false),
            "*" | "/" | "%" => (16, *p, false),
            "**" => (18, "**", true),
            _ => return None,
        },
        _ => return None,
    })
}

const ASSIGN: &[&str] = &["=", ".=", "+=", "-=", "*=", "/=", "??="];

const CASTS: &[&str] = &[
    "int", "integer", "string", "bool", "boolean", "float", "double", "array",
];

impl Parser<'_> {
    pub(crate) fn expr(&mut self) -> PResult<Expr> {
        self.binary(0)
    }

    fn binary(&mut self, min: u8) -> PResult<Expr> {
        let mut lhs = self.unary()?;
        while let Some((prec, op, right)) = self.peek().and_then(binop) {
            if prec < min {
                break;
            }
            self.bump();
            if op == "?" {
                let then = if self.is(":") {
                    None
                } else {
                    Some(Box::new(self.binary(0)?))
                };
                self.expect(":")?;
                let otherwise = self.binary(prec + 1)?;
                lhs = Expr::Ternary(Box::new(lhs), then, Box::new(otherwise));
                continue;
            }
            let rhs = self.binary(if right { prec } else { prec + 1 })?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> PResult<Expr> {
        match self.peek() {
            Some(Tok::Punct("!")) => {
                self.bump();
                Ok(Expr::Unary("!", Box::new(self.unary()?)))
            }
            Some(Tok::Punct("-")) => {
                self.bump();
                Ok(Expr::Unary("-", Box::new(self.unary()?)))
            }
            Some(Tok::Punct("+" | "@" | "&")) => {
                self.bump();
                self.unary()
            }
            Some(Tok::Punct("(")) if self.is_cast() => {
                let kind = match self.peek_at(1) {
                    Some(Tok::Ident(t)) => t.to_ascii_lowercase(),
                    _ => return Err(Fail),
                };
                self.pos += 3;
                Ok(Expr::Cast(kind, Box::new(self.unary()?)))
            }
            _ => {
                let target = self.postfix()?;
                let op = match self.peek() {
                    Some(Tok::Punct(p)) => ASSIGN.iter().find(|a| *a == p).copied(),
                    _ => None,
                };
                let assignable = matches!(target, Expr::Var(_) | Expr::Index(..) | Expr::Prop(..));
                match op {
                    Some(op) if assignable => {
                        self.bump();
                        self.eat("&");
                        let value = self.binary(4)?;
                        Ok(Expr::Assign(Box::new(target), op, Box::new(value)))
                    }
                    _ => Ok(target),
                }
            }
        }
    }

    fn is_cast(&self) -> bool {
        matches!(self.peek_at(1), Some(Tok::Ident(t)) if CASTS.contains(&t.to_ascii_lowercase().as_str()))
            && matches!(self.peek_at(2), Some(Tok::Punct(")")))
    }

    fn postfix(&mut self) -> PResult<Expr> {
        let mut e = self.primary()?;
        loop {
            if self.eat("[") {
                if self.eat("]") {
                    e = Expr::Index(Box::new(e), None);
                } else {
                    let key = self.expr()?;
                    self.expect("]")?;
                    e = Expr::Index(Box::new(e), Some(Box::new(key)));
                }
            } else if self.eat("->") || self.eat("?->") {
                let name = match self.peek() {
                    Some(Tok::Ident(n)) => n.clone(),
                    _ => return Err(Fail),
                };
                self.bump();
                if self.is("(") {
                    let args = self.args()?;
                    e = Expr::Method(Box::new(e), name, args);
                } else {
                    e = Expr::Prop(Box::new(e), name);
                }
            } else if self.is("::") || self.is("(") || self.is("++") || self.is("--") {
                return Err(Fail);
            } else {
                return Ok(e);
            }
        }
    }

    fn primary(&mut self) -> PResult<Expr> {
        let tok = self.peek().cloned().ok_or(Fail)?;
        match tok {
            Tok::Var(name) => {
                self.bump();
                Ok(Expr::Var(name))
            }
            Tok::Num(n) => {
                self.bump();
                Ok(Expr::Num(n))
            }
            Tok::Str(parts) => {
                self.bump();
                string(parts)
            }
            Tok::Punct("(") => {
                self.bump();
                let e = self.expr()?;
                self.expect(")")?;
                Ok(e)
            }
            Tok::Punct("[") => {
                self.bump();
                self.array("]")
            }
            Tok::Ident(name) => self.ident(name.trim_start_matches('\\').to_owned()),
            _ => Err(Fail),
        }
    }

    fn ident(&mut self, name: String) -> PResult<Expr> {
        self.bump();
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "array" if self.is("(") => {
                self.bump();
                return self.array(")");
            }
            "isset" => return Ok(Expr::Isset(self.args()?)),
            "empty" => {
                let mut args = self.args()?;
                return match (args.pop(), args.is_empty()) {
                    (Some(e), true) => Ok(Expr::Empty(Box::new(e))),
                    _ => Err(Fail),
                };
            }
            "true" | "false" | "null" => return Ok(Expr::Const(lower)),
            "new" | "function" | "fn" | "list" | "static" | "self" | "parent" | "match" => {
                return Err(Fail)
            }
            _ => {}
        }
        if self.eat("::") {
            let member = match self.peek() {
                Some(Tok::Ident(m)) => m.clone(),
                _ => return Err(Fail),
            };
            self.bump();
            if self.is("(") {
                return Ok(Expr::Static(name, member, self.args()?));
            }
            return Ok(Expr::ClassConst(name, member));
        }
        if self.is("(") {
            return Ok(Expr::Call(name, self.args()?));
        }
        Ok(Expr::Const(name))
    }

    fn args(&mut self) -> PResult<Vec<Expr>> {
        self.expect("(")?;
        let mut out = Vec::new();
        while !self.eat(")") {
            let named = matches!(self.peek(), Some(Tok::Ident(_)))
                && matches!(self.peek_at(1), Some(Tok::Punct(":")));
            if named || self.is("...") {
                return Err(Fail);
            }
            out.push(self.expr()?);
            if !self.eat(",") {
                self.expect(")")?;
                break;
            }
        }
        Ok(out)
    }

    /// Array literal up to `close`.
    fn array(&mut self, close: &str) -> PResult<Expr> {
        let mut items = Vec::new();
        while !self.eat(close) {
            if self.is("...") {
                return Err(Fail);
            }
            self.eat("&");
            let first = self.expr()?;
            if self.eat("=>") {
                self.eat("&");
                items.push((Some(first), self.expr()?));
            } else {
                items.push((None, first));
            }
            if !self.eat(",") {
                self.expect(close)?;
                break;
            }
        }
        Ok(Expr::Array(items))
    }
}

/// String: a literal or parts with interpolations.
fn string(parts: Vec<StrPart>) -> PResult<Expr> {
    if parts.iter().all(|p| matches!(p, StrPart::Lit(_))) {
        let text = parts
            .into_iter()
            .map(|p| match p {
                StrPart::Lit(s) | StrPart::Code(s) => s,
            })
            .collect();
        return Ok(Expr::Str(text));
    }
    let mut out = Vec::new();
    for part in parts {
        out.push(match part {
            StrPart::Lit(s) => Part::Lit(s),
            StrPart::Code(code) => Part::Expr(interp(&code)?),
        });
    }
    Ok(Expr::Interp(out))
}

/// Interpolation expression; in the simple form `$a[key]` an unquoted key is a string.
fn interp(code: &str) -> PResult<Expr> {
    let toks = lex::code_tokens(code).map_err(|_| Fail)?;
    let mut p = Parser {
        src: code,
        toks,
        pos: 0,
    };
    let e = p.expr()?;
    if p.pos != p.toks.len() {
        return Err(Fail);
    }
    Ok(match e {
        Expr::Index(base, Some(key)) => match *key {
            Expr::Const(k) => Expr::Index(base, Some(Box::new(Expr::Str(k)))),
            key => Expr::Index(base, Some(Box::new(key))),
        },
        e => e,
    })
}
