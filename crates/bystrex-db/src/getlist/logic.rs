//! Logical expression of the `?` prefix: words are searched as
//! substrings; space, `&`, `+` mean AND; `|` OR; `~` NOT; parentheses; `"phrase"`.
//! A parse error gives `None`: the condition is dropped.

use super::collate::{contains, key};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Expr {
    Word(Vec<u64>),
    Not(Box<Expr>),
    And(Vec<Expr>),
    Or(Vec<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Word(String),
    Or,
    Not,
    Open,
    Close,
}

fn tokens(text: &str) -> Option<Vec<Tok>> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut Vec<Tok>| {
        if !word.is_empty() {
            out.push(Tok::Word(std::mem::take(word)));
        }
    };
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() || c == '&' || c == '+' => flush(&mut word, &mut out),
            '|' | '~' | '(' | ')' => {
                flush(&mut word, &mut out);
                out.push(match c {
                    '|' => Tok::Or,
                    '~' => Tok::Not,
                    '(' => Tok::Open,
                    _ => Tok::Close,
                });
            }
            '"' => {
                flush(&mut word, &mut out);
                let mut phrase = String::new();
                loop {
                    match chars.next()? {
                        '"' => break,
                        c => phrase.push(c),
                    }
                }
                out.push(Tok::Word(phrase));
            }
            c => word.push(c),
        }
    }
    flush(&mut word, &mut out);
    Some(out)
}

struct Parser {
    toks: Vec<Tok>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at)
    }

    fn or(&mut self) -> Option<Expr> {
        let mut items = vec![self.and()?];
        while self.peek() == Some(&Tok::Or) {
            self.at += 1;
            items.push(self.and()?);
        }
        Some(if items.len() == 1 {
            items.pop()?
        } else {
            Expr::Or(items)
        })
    }

    fn and(&mut self) -> Option<Expr> {
        let mut items = vec![self.unary()?];
        while matches!(self.peek(), Some(Tok::Word(_) | Tok::Not | Tok::Open)) {
            items.push(self.unary()?);
        }
        Some(if items.len() == 1 {
            items.pop()?
        } else {
            Expr::And(items)
        })
    }

    fn unary(&mut self) -> Option<Expr> {
        let tok = self.peek()?.clone();
        self.at += 1;
        match tok {
            Tok::Not => Some(Expr::Not(Box::new(self.unary()?))),
            Tok::Open => {
                let inner = self.or()?;
                (self.peek() == Some(&Tok::Close)).then_some(())?;
                self.at += 1;
                Some(inner)
            }
            Tok::Word(w) => Some(Expr::Word(key(&w))),
            Tok::Or | Tok::Close => None,
        }
    }
}

pub(crate) fn parse(text: &str) -> Option<Expr> {
    let mut parser = Parser {
        toks: tokens(text)?,
        at: 0,
    };
    let expr = parser.or()?;
    (parser.at == parser.toks.len()).then_some(expr)
}

impl Expr {
    pub fn eval(&self, text: &[u64]) -> bool {
        match self {
            Expr::Word(w) => contains(text, w),
            Expr::Not(e) => !e.eval(text),
            Expr::And(items) => items.iter().all(|e| e.eval(text)),
            Expr::Or(items) => items.iter().any(|e| e.eval(text)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(expr: &str, text: &str) -> bool {
        parse(expr).unwrap().eval(&key(text))
    }

    #[test]
    fn expressions() {
        assert!(hit("(чай | кофе) & молот", "Кофе молотый"));
        assert!(!hit("чай ~зелёный", "Чай зелёный"));
        assert!(hit("чай ~зелёный", "Чай черный"));
        assert!(!hit("чай & !зелёный", "Чай черный"));
        assert!(hit("\"tea sencha\"", "Green tea sencha"));
        assert!(!hit("\"tea sencha\"", "sencha tea"));
        assert!(parse("(чай").is_none() && parse("чай |").is_none() && parse("").is_none());
    }
}
