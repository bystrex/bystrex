//! Parsing template PHP statements: output, `if`, `foreach` (regular and
//! alternative syntax), expression statements. Whatever is not parsed stays
//! an `Unknown` statement with the original text; file parsing is not aborted.

use crate::ast::{Expr, Kind, Stmt};
use crate::lex::{self, LexError, Tok, Token};

mod for_loop;

/// The construct is not parsed; statement parsing is rolled back.
#[derive(Debug)]
pub(crate) struct Fail;

pub(crate) type PResult<T> = Result<T, Fail>;

pub(crate) struct Parser<'a> {
    pub(crate) src: &'a str,
    pub(crate) toks: Vec<Token>,
    pub(crate) pos: usize,
}

/// Control constructs the converter does not translate.
const UNSUPPORTED: &[&str] = &[
    "while",
    "do",
    "switch",
    "try",
    "function",
    "class",
    "goto",
    "include",
    "include_once",
    "require",
    "require_once",
    "static",
    "const",
];

/// Statements with no output that are not needed in a Jinja template.
const SERVICE: &[&str] = &["use", "global", "namespace", "declare"];

/// Tree of a `template.php` file.
pub fn parse(src: &str) -> Result<Vec<Stmt>, LexError> {
    let toks = lex::tokens(src)?;
    let mut p = Parser { src, toks, pos: 0 };
    Ok(p.block(&[]))
}

impl Parser<'_> {
    pub(crate) fn peek(&self) -> Option<&Tok> {
        self.peek_at(0)
    }

    pub(crate) fn peek_at(&self, n: usize) -> Option<&Tok> {
        self.toks.get(self.pos + n).map(|t| &t.tok)
    }

    pub(crate) fn bump(&mut self) {
        self.pos += 1;
    }

    pub(crate) fn is(&self, p: &str) -> bool {
        matches!(self.peek(), Some(Tok::Punct(x)) if *x == p)
    }

    pub(crate) fn eat(&mut self, p: &str) -> bool {
        let found = self.is(p);
        if found {
            self.bump();
        }
        found
    }

    pub(crate) fn expect(&mut self, p: &str) -> PResult<()> {
        self.eat(p).then_some(()).ok_or(Fail)
    }

    pub(crate) fn is_kw_at(&self, n: usize, kw: &str) -> bool {
        matches!(self.peek_at(n), Some(Tok::Ident(x)) if x.eq_ignore_ascii_case(kw))
    }

    fn eat_kw(&mut self, kw: &str) -> bool {
        let found = self.is_kw_at(0, kw);
        if found {
            self.bump();
        }
        found
    }

    /// Statements up to one of `ends` (a keyword or `}`) or the end of file.
    fn block(&mut self, ends: &[&str]) -> Vec<Stmt> {
        let mut out = Vec::new();
        while let Some(tok) = self.peek() {
            let end = match tok {
                Tok::Ident(name) => ends.iter().any(|e| name.eq_ignore_ascii_case(e)),
                Tok::Punct("}") => ends.contains(&"}"),
                _ => false,
            };
            if end {
                break;
            }
            if let Some(stmt) = self.statement() {
                out.push(stmt);
            }
        }
        out
    }

    fn span(&self, from: usize) -> (usize, String) {
        let first = &self.toks[from];
        let last = self.pos.saturating_sub(1).max(from);
        let end = self.toks.get(last).map_or(first.end, |t| t.end);
        (
            first.line,
            self.src[first.start..end.max(first.start)].to_owned(),
        )
    }

    fn statement(&mut self) -> Option<Stmt> {
        let start = self.pos;
        let kind = match self.peek()? {
            Tok::Html(text) => {
                let kind = Kind::Html(text.clone());
                self.bump();
                Ok(kind)
            }
            Tok::Close | Tok::Punct(";") => {
                self.bump();
                return None;
            }
            Tok::OpenEcho => {
                self.bump();
                self.echo()
            }
            Tok::Ident(name) => {
                let name = name.to_ascii_lowercase();
                match name.as_str() {
                    "echo" | "print" => {
                        self.bump();
                        self.echo()
                    }
                    "if" => self.if_stmt(),
                    "foreach" => self.foreach_stmt(),
                    "for" => self.for_stmt(),
                    "break" | "continue" => self.jump(name == "break"),
                    "return" => self.ret(),
                    n if SERVICE.contains(&n) => {
                        self.skip();
                        Ok(Kind::Skip)
                    }
                    n if UNSUPPORTED.contains(&n) => Err(Fail),
                    _ => self.expr_stmt(),
                }
            }
            _ => self.expr_stmt(),
        };
        let kind = kind.unwrap_or_else(|Fail| {
            self.pos = start;
            self.skip();
            Kind::Unknown
        });
        if self.pos == start {
            // Guard against looping: at least one token is consumed.
            self.bump();
        }
        let (line, src) = self.span(start);
        Some(Stmt { kind, line, src })
    }

    /// End of statement: `;`, `?>` or end of file.
    fn end(&mut self) -> PResult<()> {
        match self.peek() {
            None => Ok(()),
            Some(Tok::Close) | Some(Tok::Punct(";")) => {
                self.bump();
                Ok(())
            }
            _ => Err(Fail),
        }
    }

    /// `break;`/`continue;`; with a level (`break 2;`) it is not parsed.
    fn jump(&mut self, stop: bool) -> PResult<Kind> {
        self.bump();
        self.end()?;
        Ok(Kind::Jump(if stop { "break" } else { "continue" }))
    }

    /// `return;`, `return "";` end the template output; `return $var;` means
    /// the template collects output in a variable. Any other value is not parsed.
    fn ret(&mut self) -> PResult<Kind> {
        self.bump();
        if self.end().is_ok() {
            return Ok(Kind::Return(None));
        }
        let var = match self.expr()? {
            Expr::Str(s) if s.is_empty() => None,
            Expr::Const(c) if ["null", "false"].contains(&c.to_ascii_lowercase().as_str()) => None,
            Expr::Var(v) => Some(v),
            _ => return Err(Fail),
        };
        self.end()?;
        Ok(Kind::Return(var))
    }

    fn echo(&mut self) -> PResult<Kind> {
        let mut items = vec![self.expr()?];
        while self.eat(",") {
            items.push(self.expr()?);
        }
        self.end()?;
        Ok(Kind::Echo(items))
    }

    fn expr_stmt(&mut self) -> PResult<Kind> {
        let e = self.expr()?;
        self.end()?;
        Ok(Kind::Expr(e))
    }

    fn paren(&mut self) -> PResult<crate::ast::Expr> {
        self.expect("(")?;
        let e = self.expr()?;
        self.expect(")")?;
        Ok(e)
    }

    /// `if`/`foreach` body in braces, or a single statement.
    fn body(&mut self) -> PResult<Vec<Stmt>> {
        if self.eat("{") {
            let body = self.block(&["}"]);
            self.expect("}")?;
            return Ok(body);
        }
        Ok(self.statement().into_iter().collect())
    }

    /// Before `else` after `}` there may be `?>` and whitespace HTML.
    fn find_else(&mut self) -> bool {
        let mut n = 0;
        loop {
            match self.peek_at(n) {
                Some(Tok::Close) => n += 1,
                Some(Tok::Html(t)) if t.trim().is_empty() => n += 1,
                _ => break,
            }
        }
        let found = self.is_kw_at(n, "else") || self.is_kw_at(n, "elseif");
        if found {
            self.pos += n;
        }
        found
    }

    fn if_stmt(&mut self) -> PResult<Kind> {
        self.bump();
        let cond = self.paren()?;
        let mut branches = Vec::new();
        let mut otherwise = None;
        if self.eat(":") {
            const ENDS: &[&str] = &["elseif", "else", "endif"];
            branches.push((cond, self.block(ENDS)));
            loop {
                if self.eat_kw("elseif") || (self.is_kw_at(0, "else") && self.is_kw_at(1, "if")) {
                    self.eat_kw("if");
                    let cond = self.paren()?;
                    self.expect(":")?;
                    branches.push((cond, self.block(ENDS)));
                } else if self.eat_kw("else") {
                    self.expect(":")?;
                    otherwise = Some(self.block(&["endif"]));
                } else if self.eat_kw("endif") {
                    self.end()?;
                    break;
                } else {
                    return Err(Fail);
                }
            }
        } else {
            branches.push((cond, self.body()?));
            while self.find_else() {
                if self.eat_kw("elseif") || (self.is_kw_at(1, "if") && self.eat_kw("else")) {
                    self.eat_kw("if");
                    let cond = self.paren()?;
                    branches.push((cond, self.body()?));
                } else {
                    self.eat_kw("else");
                    otherwise = Some(self.body()?);
                    break;
                }
            }
        }
        Ok(Kind::If(branches, otherwise))
    }

    fn var_name(&mut self) -> PResult<String> {
        self.eat("&");
        match self.peek() {
            Some(Tok::Var(name)) => {
                let name = name.clone();
                self.bump();
                Ok(name)
            }
            _ => Err(Fail),
        }
    }

    fn foreach_stmt(&mut self) -> PResult<Kind> {
        self.bump();
        self.expect("(")?;
        let subject = self.expr()?;
        if !self.eat_kw("as") {
            return Err(Fail);
        }
        let first = self.var_name()?;
        let (key, value) = if self.eat("=>") {
            (Some(first), self.var_name()?)
        } else {
            (None, first)
        };
        self.expect(")")?;
        let body = if self.eat(":") {
            let body = self.block(&["endforeach"]);
            if !self.eat_kw("endforeach") {
                return Err(Fail);
            }
            self.end()?;
            body
        } else {
            self.body()?
        };
        Ok(Kind::Foreach {
            subject,
            key,
            value,
            body,
        })
    }

    /// Skips an unparsed statement: up to `;` or `?>` outside brackets, or for
    /// a construct with a `{}` body, up to the closing brace.
    fn skip(&mut self) {
        let mut depth = 0usize;
        while let Some(tok) = self.peek() {
            match tok {
                Tok::Punct("(" | "[" | "{") => depth += 1,
                Tok::Punct(")" | "]") => depth = depth.saturating_sub(1),
                Tok::Punct("}") => {
                    if depth == 0 {
                        return;
                    }
                    depth -= 1;
                    if depth == 0 {
                        self.bump();
                        const MORE: &[&str] = &["else", "elseif", "catch", "finally", "while"];
                        if !MORE.iter().any(|kw| self.is_kw_at(0, kw)) {
                            return;
                        }
                        continue;
                    }
                }
                Tok::Punct(";") | Tok::Close if depth == 0 => {
                    self.bump();
                    return;
                }
                _ => {}
            }
            self.bump();
        }
    }
}

#[cfg(test)]
#[path = "parse_tests.rs"]
mod tests;
