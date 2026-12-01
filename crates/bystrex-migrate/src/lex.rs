//! Template PHP lexer: HTML between tags, the `<?php`, `<?`, `<?=`, `?>` tags,
//! and code tokens. A double-quoted string is split into parts with interpolations.

/// Part of a double-quoted string.
#[derive(Debug, Clone, PartialEq)]
pub enum StrPart {
    Lit(String),
    /// Interpolation code: `$name`, `$a[key]`, `{$a['k']}` (without the braces).
    Code(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    /// HTML outside PHP tags.
    Html(String),
    /// `<?=` is the same as `echo`.
    OpenEcho,
    /// `?>` ends a statement.
    Close,
    Var(String),
    Ident(String),
    Str(Vec<StrPart>),
    Num(String),
    Punct(&'static str),
}

#[derive(Debug, Clone)]
pub struct Token {
    pub tok: Tok,
    /// Byte range in the source.
    pub start: usize,
    pub end: usize,
    pub line: usize,
}

const PUNCT: &[&str] = &[
    "===", "!==", "<=>", "**=", "...", "??=", "?->", "->", "::", "=>", "==", "!=", "<>", "<=",
    ">=", "&&", "||", "++", "--", ".=", "+=", "-=", "*=", "/=", "??", "**", "+", "-", "*", "/",
    "%", ".", "=", "<", ">", "!", "?", ":", ";", ",", "(", ")", "[", "]", "{", "}", "&", "|", "@",
    "^", "~",
];

#[derive(Debug, thiserror::Error)]
#[error("line {line}: {message}")]
pub struct LexError {
    pub line: usize,
    pub message: String,
}

fn is_ident_start(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}

fn is_ident(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

struct Lexer<'a> {
    src: &'a str,
    pos: usize,
    out: Vec<Token>,
    /// The last computed position and its line: counting starts from it rather than
    /// from the start of the file, otherwise a large file would take quadratic time.
    mark: std::cell::Cell<(usize, usize)>,
}

impl<'a> Lexer<'a> {
    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn line_at(&self, pos: usize) -> usize {
        let (from, line) = self.mark.get();
        let line = match self.src.get(from.min(pos)..from.max(pos)) {
            Some(gap) if pos >= from => line + gap.matches('\n').count(),
            Some(gap) => line - gap.matches('\n').count(),
            None => self.src[..pos].matches('\n').count() + 1,
        };
        self.mark.set((pos, line));
        line
    }

    fn push(&mut self, tok: Tok, start: usize) {
        let line = self.line_at(start);
        self.out.push(Token {
            tok,
            start,
            end: self.pos,
            line,
        });
    }

    fn error(&self, message: &str) -> LexError {
        LexError {
            line: self.line_at(self.pos),
            message: message.to_owned(),
        }
    }

    /// HTML up to the opening tag.
    fn html(&mut self) {
        let start = self.pos;
        let len = self.rest().find("<?").unwrap_or(self.rest().len());
        self.pos += len;
        if len > 0 {
            let text = self.src[start..self.pos].to_owned();
            self.push(Tok::Html(text), start);
        }
        let start = self.pos;
        let rest = self.rest();
        if rest.starts_with("<?=") {
            self.pos += 3;
            self.push(Tok::OpenEcho, start);
        } else if rest.len() >= 5 && rest[..5].eq_ignore_ascii_case("<?php") {
            self.pos += 5;
        } else if rest.starts_with("<?") {
            self.pos += 2;
        }
    }

    /// Code up to `?>` or the end of file. Returns `true` if the code is closed by a tag.
    fn code(&mut self) -> Result<bool, LexError> {
        loop {
            let rest = self.rest();
            let Some(c) = rest.chars().next() else {
                return Ok(false);
            };
            let start = self.pos;
            if rest.starts_with("?>") {
                self.pos += 2;
                self.push(Tok::Close, start);
                // PHP does not output a newline right after `?>`.
                if self.rest().starts_with("\r\n") {
                    self.pos += 2;
                } else if self.rest().starts_with('\n') {
                    self.pos += 1;
                }
                return Ok(true);
            }
            if c.is_whitespace() {
                self.pos += c.len_utf8();
            } else if rest.starts_with("//") || c == '#' {
                let end = rest
                    .char_indices()
                    .find(|(i, ch)| *ch == '\n' || rest[*i..].starts_with("?>"))
                    .map_or(rest.len(), |(i, _)| i);
                self.pos += end;
            } else if let Some(body) = rest.strip_prefix("/*") {
                let end = body
                    .find("*/")
                    .ok_or_else(|| self.error("the comment is not closed"))?;
                self.pos += end + 4;
            } else if c == '$' && rest[1..].starts_with(is_ident_start) {
                let len = 1 + ident_len(&rest[1..]);
                self.pos += len;
                self.push(Tok::Var(rest[1..len].to_owned()), start);
            } else if is_ident_start(c) || c == '\\' {
                let len = rest
                    .char_indices()
                    .find(|(_, ch)| !is_ident(*ch) && *ch != '\\')
                    .map_or(rest.len(), |(i, _)| i);
                self.pos += len;
                self.push(Tok::Ident(rest[..len].to_owned()), start);
            } else if c.is_ascii_digit() {
                let len = rest
                    .char_indices()
                    .find(|(_, ch)| !ch.is_ascii_alphanumeric() && *ch != '.' && *ch != '_')
                    .map_or(rest.len(), |(i, _)| i);
                self.pos += len;
                self.push(Tok::Num(rest[..len].to_owned()), start);
            } else if c == '\'' {
                let (text, len) =
                    single(rest).ok_or_else(|| self.error("the string is not closed"))?;
                self.pos += len;
                self.push(Tok::Str(vec![StrPart::Lit(text)]), start);
            } else if c == '"' {
                let (parts, len) =
                    double(rest).ok_or_else(|| self.error("the string is not closed"))?;
                self.pos += len;
                self.push(Tok::Str(parts), start);
            } else if rest.starts_with("<<<") {
                let (text, len) =
                    heredoc(rest).ok_or_else(|| self.error("heredoc is not closed"))?;
                self.pos += len;
                self.push(Tok::Str(vec![StrPart::Lit(text)]), start);
            } else if let Some(p) = PUNCT.iter().find(|p| rest.starts_with(**p)) {
                self.pos += p.len();
                self.push(Tok::Punct(p), start);
            } else {
                return Err(self.error(&format!("unexpected character \"{c}\"")));
            }
        }
    }
}

fn ident_len(s: &str) -> usize {
    s.char_indices()
        .find(|(_, ch)| !is_ident(*ch))
        .map_or(s.len(), |(i, _)| i)
}

/// Heredoc and nowdoc `<<<ID … ID`: text without interpolations; the closing
/// marker's indentation is not stripped, since the string text does not matter for parsing.
fn heredoc(s: &str) -> Option<(String, usize)> {
    let head = s.get(3..)?.trim_start_matches([' ', '\t']);
    let skipped = s.len() - 3 - head.len();
    let quoted = head.starts_with(['\'', '"']);
    let name_from = usize::from(quoted);
    let name_len = ident_len(head.get(name_from..)?);
    if name_len == 0 {
        return None;
    }
    let name = &head[name_from..name_from + name_len];
    let after = name_from + name_len + usize::from(quoted);
    let body_start = 3 + skipped + after + head.get(after..)?.find('\n')? + 1;
    let mut at = body_start;
    for line in s[body_start..].split_inclusive('\n') {
        let trimmed = line.trim_start_matches([' ', '\t']);
        if let Some(rest) = trimmed.strip_prefix(name) {
            if !rest.starts_with(is_ident) {
                let end = at + (line.len() - trimmed.len()) + name.len();
                let text = s[body_start..at].trim_end_matches('\n').to_owned();
                return Some((text, end));
            }
        }
        at += line.len();
    }
    None
}

/// Single-quoted string: `\'` and `\\` are the only escapes.
fn single(s: &str) -> Option<(String, usize)> {
    let mut out = String::new();
    let mut chars = s.char_indices().skip(1);
    while let Some((i, c)) = chars.next() {
        match c {
            '\'' => return Some((out, i + 1)),
            '\\' => match chars.next() {
                Some((_, n @ ('\'' | '\\'))) => out.push(n),
                Some((_, n)) => {
                    out.push('\\');
                    out.push(n);
                }
                None => return None,
            },
            c => out.push(c),
        }
    }
    None
}

/// Double-quoted string with interpolations `$x`, `$x[k]`, `$x->p`, `{$…}`.
fn double(s: &str) -> Option<(Vec<StrPart>, usize)> {
    let mut parts = Vec::new();
    let mut lit = String::new();
    let mut i = 1;
    let flush = |lit: &mut String, parts: &mut Vec<StrPart>| {
        if !lit.is_empty() {
            parts.push(StrPart::Lit(std::mem::take(lit)));
        }
    };
    while i < s.len() {
        let rest = &s[i..];
        let c = rest.chars().next()?;
        if c == '"' {
            flush(&mut lit, &mut parts);
            return Some((parts, i + 1));
        }
        if c == '\\' {
            let n = rest[1..].chars().next()?;
            match n {
                'n' => lit.push('\n'),
                't' => lit.push('\t'),
                'r' => lit.push('\r'),
                '"' | '\\' | '$' => lit.push(n),
                other => {
                    lit.push('\\');
                    lit.push(other);
                }
            }
            i += 1 + n.len_utf8();
        } else if rest.starts_with("{$") {
            let end = brace_end(rest)?;
            flush(&mut lit, &mut parts);
            parts.push(StrPart::Code(rest[1..end].to_owned()));
            i += end + 1;
        } else if c == '$' && rest[1..].starts_with(is_ident_start) {
            let mut len = 1 + ident_len(&rest[1..]);
            let tail = &rest[len..];
            if tail.starts_with('[') {
                if let Some(close) = tail.find(']') {
                    len += close + 1;
                }
            } else if let Some(prop) = tail.strip_prefix("->") {
                if prop.starts_with(is_ident_start) {
                    len += 2 + ident_len(prop);
                }
            }
            flush(&mut lit, &mut parts);
            parts.push(StrPart::Code(rest[..len].to_owned()));
            i += len;
        } else {
            lit.push(c);
            i += c.len_utf8();
        }
    }
    None
}

/// End of `{$…}`, accounting for nested brackets and strings.
fn brace_end(s: &str) -> Option<usize> {
    let mut depth = 0;
    let mut quote: Option<char> = None;
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match (quote, c) {
            (Some(_), '\\') => {
                chars.next();
            }
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, '{') => depth += 1,
            (None, '}') => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Tokens of a `template.php` file.
pub fn tokens(src: &str) -> Result<Vec<Token>, LexError> {
    let mut lx = Lexer {
        src,
        pos: 0,
        out: Vec::new(),
        mark: std::cell::Cell::new((0, 1)),
    };
    while lx.pos < src.len() {
        lx.html();
        if lx.pos < src.len() || matches!(lx.out.last(), Some(t) if t.tok == Tok::OpenEcho) {
            lx.code()?;
        }
    }
    Ok(lx.out)
}

/// Tokens of a code fragment without tags (an interpolation in a string).
pub fn code_tokens(code: &str) -> Result<Vec<Token>, LexError> {
    let mut lx = Lexer {
        src: code,
        pos: 0,
        out: Vec::new(),
        mark: std::cell::Cell::new((0, 1)),
    };
    lx.code()?;
    Ok(lx.out)
}

#[cfg(test)]
mod tests;
