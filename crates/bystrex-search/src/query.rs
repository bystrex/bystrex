//! Search query parsing, as on the 1C-Bitrix search page.
//!
//! Words are replaced with stems, quoted phrases are searched without stems.
//! `и and + &` is AND, `или or |` is OR, `не нет not without ~ !` is NOT, parentheses group;
//! words without an operator are joined with AND. Cases are `query-parse` in
//! `fixtures/compat/search-cases.json`.

use serde::Serialize;
use thiserror::Error;

use crate::words::{canonical, is_word_char, word_stems};

/// How many quoted phrases are taken into account.
const MAX_PHRASES: usize = 100;
/// How many words take part in the search; the rest count as found everywhere.
pub const MAX_WORDS: usize = 10;
/// Maximum length of the parsed expression, in characters.
const MAX_EXPRESSION: usize = 2000;

/// Query error; the codes match Bitrix.
#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize)]
pub enum QueryError {
    #[error("Unbalanced parenthesis")]
    Bracket,
    #[error("Error near \"{0}\"")]
    Syntax(String),
    #[error("Empty search query (the query has no letters or digits).")]
    Empty,
    #[error("The search query exceeds the maximum length.")]
    TooLong,
}

impl QueryError {
    pub fn code(&self) -> u8 {
        match self {
            Self::Bracket => 1,
            Self::Syntax(_) => 2,
            Self::Empty => 3,
            Self::TooLong => 4,
        }
    }
}

/// A parsed query.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// A word: found if the document has any of its stems.
    Word(Vec<String>),
    /// A quoted phrase: whole words, in a row.
    Phrase(Vec<String>),
    /// A word over the limit: true for every document.
    All,
    Not(Box<Expr>),
    And(Vec<Expr>),
    Or(Vec<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Open,
    Close,
    And,
    Or,
    Not,
    Word(Vec<String>),
    Phrase(usize, Vec<String>),
}

impl Tok {
    fn ends_operand(&self) -> bool {
        matches!(self, Self::Close | Self::Word(_) | Self::Phrase(..))
    }
}

/// Query → expression. The second part is the expression as a string, as Bitrix shows it.
pub fn parse(query: &str) -> (Result<Expr, QueryError>, String) {
    let tokens = clean(lex(query));
    let text = render(&tokens);
    if !tokens
        .iter()
        .any(|t| matches!(t, Tok::Word(_) | Tok::Phrase(..)))
    {
        return (Err(QueryError::Empty), text);
    }
    let mut depth = 0i32;
    for t in &tokens {
        depth += match t {
            Tok::Open => 1,
            Tok::Close => -1,
            _ => 0,
        };
        if depth < 0 {
            return (Err(QueryError::Bracket), text);
        }
    }
    if depth != 0 {
        return (Err(QueryError::Bracket), text);
    }
    if text.chars().count() > MAX_EXPRESSION {
        return (Err(QueryError::TooLong), text);
    }
    let mut parser = Parser {
        tokens: &tokens,
        at: 0,
        words: 0,
    };
    let result = parser.or().and_then(|expr| match tokens.get(parser.at) {
        None => Ok(expr),
        Some(t) => Err(QueryError::Syntax(render_tok(t))),
    });
    (result, text)
}

fn lex(query: &str) -> Vec<Tok> {
    let chars: Vec<char> = query.chars().collect();
    let mut out = Vec::new();
    let mut phrases = 0;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '"' || c == '\'' {
            if let Some(len) = chars[i + 1..].iter().position(|&q| q == c) {
                let text: String = chars[i + 1..i + 1 + len].iter().collect();
                let words: Vec<String> = crate::words::split(&text)
                    .map(|(_, _, w)| canonical(w))
                    .collect();
                if !words.is_empty() && phrases < MAX_PHRASES {
                    out.push(Tok::Phrase(phrases, words));
                    phrases += 1;
                }
                i += len + 2;
                continue;
            }
        }
        if is_word_char(c) {
            let len = chars[i..].iter().take_while(|&&c| is_word_char(c)).count();
            let word: String = chars[i..i + len].iter().collect();
            i += len;
            match canonical(&word).as_str() {
                "И" | "AND" => out.push(Tok::And),
                "ИЛИ" | "OR" => out.push(Tok::Or),
                "НЕ" | "НЕТ" | "NOT" | "WITHOUT" => out.push(Tok::Not),
                _ => {
                    let stems = word_stems(&word);
                    if !stems.is_empty() {
                        out.push(Tok::Word(stems));
                    }
                }
            }
            continue;
        }
        match c {
            '(' => out.push(Tok::Open),
            ')' => out.push(Tok::Close),
            '&' | '+' => out.push(Tok::And),
            '|' => out.push(Tok::Or),
            '~' | '!' => out.push(Tok::Not),
            _ => {}
        }
        i += 1;
    }
    out
}

/// Removes dangling operators and puts AND between adjacent words.
fn clean(tokens: Vec<Tok>) -> Vec<Tok> {
    let mut out: Vec<Tok> = Vec::new();
    let mut binary: Option<Tok> = None;
    let mut negate = false;
    for t in tokens {
        let after_operand = out.last().is_some_and(Tok::ends_operand);
        match t {
            Tok::And | Tok::Or => {
                if after_operand {
                    binary = Some(t);
                }
            }
            Tok::Not => negate = true,
            Tok::Close => {
                binary = None;
                negate = false;
                out.push(t);
            }
            Tok::Open | Tok::Word(_) | Tok::Phrase(..) => {
                if after_operand {
                    out.push(binary.take().unwrap_or(Tok::And));
                }
                binary = None;
                if std::mem::take(&mut negate) {
                    out.push(Tok::Not);
                }
                out.push(t);
            }
        }
    }
    out
}

fn render_tok(t: &Tok) -> String {
    match t {
        Tok::Open => "(".into(),
        Tok::Close => ")".into(),
        Tok::And => "&&".into(),
        Tok::Or => "||".into(),
        Tok::Not => "!".into(),
        Tok::Word(stems) => format!("( {} )", stems.join(" || ")),
        Tok::Phrase(n, _) => format!("<phrase {n}>"),
    }
}

fn render(tokens: &[Tok]) -> String {
    let mut out = String::from("(");
    for t in tokens {
        out.push(' ');
        out.push_str(&render_tok(t));
    }
    out.push_str(" )");
    out
}

struct Parser<'a> {
    tokens: &'a [Tok],
    at: usize,
    words: usize,
}

impl Parser<'_> {
    fn eat(&mut self, want: &Tok) -> bool {
        let hit = self.tokens.get(self.at) == Some(want);
        if hit {
            self.at += 1;
        }
        hit
    }

    fn or(&mut self) -> Result<Expr, QueryError> {
        let mut parts = vec![self.and()?];
        while self.eat(&Tok::Or) {
            parts.push(self.and()?);
        }
        Ok(if parts.len() == 1 {
            parts.remove(0)
        } else {
            Expr::Or(parts)
        })
    }

    fn and(&mut self) -> Result<Expr, QueryError> {
        let mut parts = vec![self.factor()?];
        while self.eat(&Tok::And) {
            parts.push(self.factor()?);
        }
        Ok(if parts.len() == 1 {
            parts.remove(0)
        } else {
            Expr::And(parts)
        })
    }

    fn factor(&mut self) -> Result<Expr, QueryError> {
        let Some(t) = self.tokens.get(self.at) else {
            return Err(QueryError::Syntax(String::new()));
        };
        self.at += 1;
        match t {
            Tok::Not => Ok(Expr::Not(Box::new(self.factor()?))),
            Tok::Open => {
                let inner = self.or()?;
                if self.eat(&Tok::Close) {
                    Ok(inner)
                } else {
                    Err(QueryError::Bracket)
                }
            }
            Tok::Word(stems) => {
                self.words += 1;
                Ok(if self.words > MAX_WORDS {
                    Expr::All
                } else {
                    Expr::Word(stems.clone())
                })
            }
            Tok::Phrase(_, words) => Ok(Expr::Phrase(words.clone())),
            other => Err(QueryError::Syntax(render_tok(other))),
        }
    }
}
