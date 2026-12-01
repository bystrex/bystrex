//! Block calls in template or page text:
//! `{{ block("bx:iblock.list", iblock="news", limit=3) }}`.
//! The "Block parameters" dialog finds the call and rewrites its arguments:
//! parameters live in the file, not in the database.

use std::ops::Range;

use serde_json::Value as Json;

use crate::layout::core_component;

/// Value of a named argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arg {
    Str(String),
    Int(i64),
    Bool(bool),
    /// A template expression (`limit=n`, `iblock=page.code`): edited as text.
    Raw(String),
}

impl Arg {
    /// Argument text in the source.
    pub fn source(&self) -> String {
        match self {
            Arg::Str(s) => serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\"")),
            Arg::Int(n) => n.to_string(),
            Arg::Bool(b) => b.to_string(),
            Arg::Raw(expr) => expr.clone(),
        }
    }

    /// Value for the form field.
    pub fn text(&self) -> String {
        match self {
            Arg::Str(s) => s.clone(),
            other => other.source(),
        }
    }

    /// Whether it matches the value the block was called with. An expression matches any.
    fn matches(&self, value: &Json) -> bool {
        match self {
            Arg::Str(s) => value.as_str() == Some(s),
            Arg::Int(n) => value.as_i64() == Some(*n),
            Arg::Bool(b) => value.as_bool() == Some(*b),
            Arg::Raw(_) => true,
        }
    }
}

/// A block call in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockCall {
    /// Name as written: `bx:iblock.list`, `bitrix:menu`, `menu`.
    pub name: String,
    pub args: Vec<(String, Arg)>,
    /// Bytes of `block(...)` in the text.
    pub span: Range<usize>,
}

impl BlockCall {
    pub fn arg(&self, key: &str) -> Option<&Arg> {
        self.args.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// Whether this is the call that rendered block `name` with arguments `given`.
    pub fn matches(&self, name: &str, given: &[(String, Json)]) -> bool {
        core_component(&self.name) == core_component(name)
            && self.args.len() == given.len()
            && self.args.iter().all(|(key, arg)| {
                given
                    .iter()
                    .find(|(k, _)| k == key)
                    .is_some_and(|(_, v)| arg.matches(v))
            })
    }
}

/// All block calls in the text; calls that cannot be parsed are skipped.
pub fn find(text: &str) -> Vec<BlockCall> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("block(").map(|i| i + from) {
        from = at + "block(".len();
        let ident_before = text[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.');
        if ident_before {
            continue;
        }
        if let Some((name, args, end)) = parse_call(text, from) {
            out.push(BlockCall {
                name,
                args,
                span: at..end,
            });
            from = end;
        }
    }
    out
}

/// Text with the call's arguments rewritten; the block name stays as it was.
pub fn rewrite(text: &str, call: &BlockCall, args: &[(String, Arg)]) -> String {
    let mut src = format!("block({}", Arg::Str(call.name.clone()).source());
    for (key, value) in args {
        src.push_str(&format!(", {key}={}", value.source()));
    }
    src.push(')');
    format!(
        "{}{src}{}",
        &text[..call.span.start],
        &text[call.span.end..]
    )
}

type Parsed = (String, Vec<(String, Arg)>, usize);

/// Parses arguments after `block(`; returns the name, arguments and the end of the call.
fn parse_call(text: &str, start: usize) -> Option<Parsed> {
    let mut p = Cursor { text, pos: start };
    p.ws();
    let name = p.string()?;
    let mut args = Vec::new();
    loop {
        p.ws();
        match p.next()? {
            ')' => return Some((name, args, p.pos)),
            ',' => {}
            _ => return None,
        }
        p.ws();
        if p.peek() == Some(')') {
            p.next();
            return Some((name, args, p.pos));
        }
        let key = p.ident()?;
        p.ws();
        if p.next()? != '=' {
            return None;
        }
        p.ws();
        let raw = p.expr()?;
        args.push((key, classify(raw.trim())));
    }
}

fn classify(raw: &str) -> Arg {
    if let Some(s) = Cursor::new(raw).string_exact() {
        return Arg::Str(s);
    }
    if let Ok(n) = raw.parse::<i64>() {
        return Arg::Int(n);
    }
    match raw {
        "true" | "True" => Arg::Bool(true),
        "false" | "False" => Arg::Bool(false),
        _ => Arg::Raw(raw.to_owned()),
    }
}

struct Cursor<'a> {
    text: &'a str,
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, pos: 0 }
    }
    fn peek(&self) -> Option<char> {
        self.text[self.pos..].chars().next()
    }
    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }
    fn ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.next();
        }
    }
    fn ident(&mut self) -> Option<String> {
        let start = self.pos;
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            self.next();
        }
        (self.pos > start).then(|| self.text[start..self.pos].to_owned())
    }
    /// A string literal in `"` or `'` quotes with `\` escaping.
    fn string(&mut self) -> Option<String> {
        let quote = self.next().filter(|q| *q == '"' || *q == '\'')?;
        let mut out = String::new();
        loop {
            match self.next()? {
                c if c == quote => return Some(out),
                '\\' => out.push(match self.next()? {
                    'n' => '\n',
                    't' => '\t',
                    'r' => '\r',
                    other => other,
                }),
                c => out.push(c),
            }
        }
    }
    /// The whole text is one string literal.
    fn string_exact(&mut self) -> Option<String> {
        let s = self.string()?;
        (self.pos == self.text.len()).then_some(s)
    }
    /// An expression up to a top-level comma or parenthesis.
    fn expr(&mut self) -> Option<String> {
        let start = self.pos;
        let mut depth = 0usize;
        loop {
            match self.peek()? {
                '"' | '\'' => {
                    self.string()?;
                    continue;
                }
                '(' | '[' | '{' => depth += 1,
                ')' | ',' if depth == 0 => break,
                ')' | ']' | '}' => depth = depth.checked_sub(1)?,
                _ => {}
            }
            self.next();
        }
        (self.pos > start).then(|| self.text[start..self.pos].to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PAGE: &str = "<h1>{{ title }}</h1>\n{{ block(\"bx:menu\", name='top') }}\n\
        {{ block(\"bx:iblock.list\", iblock=\"news\", limit=3) }}\n\
        {{ block(\"bx:iblock.list\", iblock=\"news\", limit=page.size or 5) }}\n\
        {{ myblock(\"x\") }} {{ block(\"search\") }}";

    #[test]
    fn finds_calls_and_literals() {
        let calls = find(PAGE);
        assert_eq!(calls.len(), 4);
        assert_eq!(calls[0].arg("name"), Some(&Arg::Str("top".into())));
        assert_eq!(calls[1].arg("limit"), Some(&Arg::Int(3)));
        assert_eq!(
            calls[2].arg("limit"),
            Some(&Arg::Raw("page.size or 5".into()))
        );
        assert!(calls[3].args.is_empty());
        assert_eq!(&PAGE[calls[3].span.clone()], "block(\"search\")");
    }

    #[test]
    fn matches_by_name_and_values() {
        let calls = find(PAGE);
        let given = vec![
            ("iblock".to_owned(), json!("news")),
            ("limit".to_owned(), json!(5)),
        ];
        // Literal 3 did not match; an expression matches any value.
        assert!(!calls[1].matches("iblock.list", &given));
        assert!(calls[2].matches("bitrix:iblock.list", &given));
        assert!(calls[0].matches("menu", &[("name".into(), json!("top"))]));
    }

    #[test]
    fn rewrite_changes_only_the_call() {
        let calls = find(PAGE);
        let args = vec![
            ("iblock".to_owned(), Arg::Str("blog".into())),
            ("limit".to_owned(), Arg::Int(7)),
        ];
        let text = rewrite(PAGE, &calls[1], &args);
        assert!(text.contains("{{ block(\"bx:iblock.list\", iblock=\"blog\", limit=7) }}"));
        assert!(text.contains("limit=page.size or 5"));
        assert_eq!(find(&text).len(), 4);
    }
}
