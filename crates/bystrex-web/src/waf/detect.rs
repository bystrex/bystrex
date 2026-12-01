//! Detecting attacks in one request value: SQL injection, XSS, path
//! and PHP injection. Each finding is a place where a space breaks the construct
//! ("union sel ect", "<scr ipt", "on error=", ". ./"), or a null byte,
//! which is replaced with a space. The rules are deliberately narrow: plain text in any language,
//! addresses and HTML entities in it do not trigger them.

use super::entities;

/// The attack class, which is also the entry code in the intrusion log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Sql,
    Xss,
    Php,
}

impl Kind {
    pub fn action(self) -> &'static str {
        match self {
            Kind::Sql => "filter.sql",
            Kind::Xss => "filter.xss",
            Kind::Php => "filter.php",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Kind::Sql => "SQL injection",
            Kind::Xss => "XSS",
            Kind::Php => "path or PHP injection",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fix {
    /// Insert a space before the byte.
    Space(usize),
    /// Replace the byte with a space.
    Blank(usize),
}

impl Fix {
    fn at(self) -> usize {
        match self {
            Fix::Space(at) | Fix::Blank(at) => at,
        }
    }
}

const SQL_FUNCTIONS: &[&str] = &[
    "sleep",
    "benchmark",
    "pg_sleep",
    "load_file",
    "extractvalue",
    "updatexml",
];
/// A dangerous statement after `;` and the word that must follow it.
const SQL_STATEMENTS: &[(&str, &[&str])] = &[
    ("drop", &["table", "database", "schema", "user"]),
    ("delete", &["from"]),
    ("insert", &["into"]),
    ("alter", &["table", "user"]),
    (
        "create",
        &["table", "database", "user", "function", "procedure"],
    ),
    ("truncate", &["table"]),
    ("grant", &["all", "select", "insert", "update", "delete"]),
];
const TAGS: &[&str] = &[
    "script", "iframe", "frame", "frameset", "object", "embed", "applet", "base", "meta", "link",
    "style", "svg", "math", "template",
];
const SCHEMES: &[&str] = &["javascript:", "vbscript:", "livescript:", "data:text/html"];
const WRAPPERS: &[&str] = &[
    "php", "phar", "file", "expect", "zip", "glob", "data", "zlib", "rar", "ogg", "ssh2",
];

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// A slice no longer than `len` from position `from`: the search does not go past it,
/// and a long value does not make the check quadratic.
fn window(s: &[u8], from: usize, len: usize) -> &[u8] {
    &s[from.min(s.len())..(from + len).min(s.len())]
}

fn find(s: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    s.get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

/// Whitespace and `/* … */` comments: what separates words in SQL.
fn skip_gap(s: &[u8], mut i: usize) -> usize {
    loop {
        match s.get(i) {
            Some(b) if b.is_ascii_whitespace() || *b == 0x0b => i += 1,
            Some(b'/') if s.get(i + 1) == Some(&b'*') => match find(window(s, i, 512), b"*/", 2) {
                Some(end) => i += end + 2,
                None => return s.len(),
            },
            _ => return i,
        }
    }
}

/// The whole word `w` at position `i`.
fn word(s: &[u8], i: usize, w: &str) -> bool {
    let w = w.as_bytes();
    s.get(i..).is_some_and(|rest| rest.starts_with(w))
        && (i == 0 || !is_word(s[i - 1]))
        && s.get(i + w.len()).is_none_or(|b| !is_word(*b))
}

/// After a separator (at least one) comes one of the words; its start and the word itself.
fn next_word<'w>(s: &[u8], i: usize, words: &[&'w str]) -> Option<(usize, &'w str)> {
    let j = skip_gap(s, i);
    if j == i {
        return None;
    }
    words.iter().find(|w| word(s, j, w)).map(|w| (j, *w))
}

fn mid(start: usize, w: &str) -> Fix {
    Fix::Space(start + w.len() / 2)
}

/// The operand end: a quoted string, a number or a word.
fn operand(s: &[u8], i: usize) -> Option<usize> {
    match s.get(i)? {
        q @ (b'\'' | b'"') => find(s, &[*q], i + 1).map(|e| e + 1),
        b if is_word(*b) => Some(i + s[i..].iter().take_while(|b| is_word(**b)).count()),
        _ => None,
    }
}

/// `' or 'a'='a`, `1 and 1=1`: a logical operator and a comparison after it.
fn tautology(s: &[u8], i: usize, out: &mut Vec<(Kind, Fix)>) {
    let k = skip_gap(s, i);
    let (op, len) = if word(s, k, "or") || word(s, k, "and") || word(s, k, "xor") {
        let len = s[k..].iter().take_while(|b| is_word(**b)).count();
        (k, len)
    } else if s[k..].starts_with(b"||") || s[k..].starts_with(b"&&") {
        (k, 2)
    } else {
        return;
    };
    let Some(end) = operand(s, skip_gap(s, op + len)) else {
        return;
    };
    let n = skip_gap(s, end);
    let compare = matches!(s.get(n), Some(b'=' | b'<' | b'>'))
        || ["like", "between"].iter().any(|w| word(s, n, w));
    if compare {
        out.push((Kind::Sql, Fix::Space(op + 1)));
    }
}

fn sql(s: &[u8], out: &mut Vec<(Kind, Fix)>) {
    for i in 0..s.len() {
        let b = s[i];
        let starts_word = is_word(b) && (i == 0 || !is_word(s[i - 1]));
        if starts_word {
            if word(s, i, "union") {
                let mut j = i + 5;
                if let Some((k, w)) = next_word(s, j, &["all", "distinct"]) {
                    j = k + w.len();
                }
                if let Some((k, w)) = next_word(s, j, &["select"]) {
                    out.push((Kind::Sql, mid(k, w)));
                }
            }
            if word(s, i, "waitfor") && next_word(s, i + 7, &["delay", "time"]).is_some() {
                out.push((Kind::Sql, mid(i, "waitfor")));
            }
            if word(s, i, "into") {
                if let Some((k, w)) = next_word(s, i + 4, &["outfile", "dumpfile"]) {
                    out.push((Kind::Sql, mid(k, w)));
                }
            }
            if word(s, i, "information_schema") {
                out.push((Kind::Sql, mid(i, "information_schema")));
            }
            for f in SQL_FUNCTIONS {
                if word(s, i, f) && s.get(skip_gap(s, i + f.len())) == Some(&b'(') {
                    out.push((Kind::Sql, mid(i, f)));
                }
            }
            if s[i].is_ascii_digit() {
                let end = i + s[i..].iter().take_while(|b| is_word(**b)).count();
                if s[i..end].iter().all(u8::is_ascii_digit) && skip_gap(s, end) > end {
                    tautology(s, end, out);
                }
            }
        }
        if matches!(b, b'\'' | b'"' | b')') {
            tautology(s, i + 1, out);
        }
        if b == b'\'' {
            let k = skip_gap(s, i + 1);
            if s[k..].starts_with(b"--") && s.get(k + 2).is_none_or(u8::is_ascii_whitespace) {
                out.push((Kind::Sql, Fix::Space(k + 1)));
            }
        }
        if b == b';' {
            let k = skip_gap(s, i + 1);
            for (statement, objects) in SQL_STATEMENTS {
                if word(s, k, statement) && next_word(s, k + statement.len(), objects).is_some() {
                    out.push((Kind::Sql, mid(k, statement)));
                }
            }
        }
    }
}

/// Inside a `<name …>` tag: `on…=` handler attributes.
fn handlers(s: &[u8], from: usize, out: &mut Vec<(Kind, Fix)>) {
    let end = find(window(s, from, 1024), b">", 0).map_or((from + 1024).min(s.len()), |e| from + e);
    let mut p = from;
    while p + 2 < end {
        let after_sep = matches!(
            s[p - 1],
            b' ' | b'\t' | b'\n' | b'\r' | 0x0c | b'/' | b'"' | b'\''
        );
        if after_sep && s[p..].starts_with(b"on") {
            let name = s[p + 2..end]
                .iter()
                .take_while(|b| b.is_ascii_alphabetic())
                .count();
            let mut q = p + 2 + name;
            while s.get(q).is_some_and(u8::is_ascii_whitespace) {
                q += 1;
            }
            if name > 0 && s.get(q) == Some(&b'=') {
                out.push((Kind::Xss, Fix::Space(p + 2)));
            }
        }
        p += 1;
    }
}

fn xss(s: &[u8], out: &mut Vec<(Kind, Fix)>) {
    for i in 0..s.len() {
        if s[i] == b'<' {
            let mut k = i + 1;
            if s.get(k) == Some(&b'/') {
                k += 1;
            }
            let len = s[k..]
                .iter()
                .take_while(|b| b.is_ascii_alphanumeric())
                .count();
            if len > 0 && s[k].is_ascii_alphabetic() {
                let tag = &s[k..k + len];
                if let Some(t) = TAGS.iter().find(|t| t.as_bytes() == tag) {
                    out.push((Kind::Xss, mid(k, t)));
                }
                handlers(s, k + len, out);
            }
        }
        if word(s, i, "expression") && s.get(skip_gap(s, i + 10)) == Some(&b'(') {
            out.push((Kind::Xss, mid(i, "expression")));
        }
    }
    // The link scheme: the browser skips tabs and line breaks inside it,
    // while a space makes the scheme invalid, so a space is what breaks it.
    let kept: Vec<usize> = (0..s.len()).filter(|&i| s[i] >= b' ').collect();
    let compact: Vec<u8> = kept.iter().map(|&i| s[i]).collect();
    for scheme in SCHEMES {
        let colon = scheme.find(':').unwrap_or(0);
        let mut from = 0;
        while let Some(p) = find(&compact, scheme.as_bytes(), from) {
            out.push((Kind::Xss, Fix::Space(kept[p + colon])));
            from = p + 1;
        }
    }
}

fn php(s: &[u8], out: &mut Vec<(Kind, Fix)>) {
    for i in 0..s.len() {
        match s[i] {
            0 => out.push((Kind::Php, Fix::Blank(i))),
            b'.' if s[i + 1..].starts_with(b"./") || s[i + 1..].starts_with(b".\\") => {
                out.push((Kind::Php, Fix::Space(i + 1)));
            }
            b'<' if s[i + 1..].starts_with(b"?php") || s[i + 1..].starts_with(b"?=") => {
                out.push((Kind::Php, Fix::Space(i + 1)));
            }
            _ => {}
        }
        for w in WRAPPERS {
            if word(s, i, w) && s[i + w.len()..].starts_with(b"://") {
                out.push((Kind::Php, Fix::Space(i + w.len())));
            }
        }
    }
}

fn hits(value: &str) -> Vec<(Kind, Fix)> {
    let lower = value.as_bytes().to_ascii_lowercase();
    let mut out = Vec::new();
    sql(&lower, &mut out);
    xss(&lower, &mut out);
    php(&lower, &mut out);
    out
}

/// Ordinary values (codes, numbers, words) need no checking.
fn plain(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b',' | b'-'))
}

/// Attack classes in the value, without repeats.
pub fn scan(value: &str) -> Vec<Kind> {
    if plain(value) {
        return Vec::new();
    }
    let mut kinds: Vec<Kind> = hits(value).into_iter().map(|(k, _)| k).collect();
    if value.contains('&') {
        kinds.extend(hits(&entities::decode(value)).into_iter().map(|(k, _)| k));
    }
    kinds.sort();
    kinds.dedup();
    kinds
}

fn apply(value: &str, mut fixes: Vec<Fix>) -> String {
    fixes.sort_by_key(|f| std::cmp::Reverse(f.at()));
    fixes.dedup();
    let mut bytes = value.as_bytes().to_vec();
    for fix in fixes {
        match fix {
            Fix::Space(at) if at <= bytes.len() => bytes.insert(at, b' '),
            Fix::Blank(at) if at < bytes.len() => bytes[at] = b' ',
            _ => {}
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// A safe version of the value: dangerous constructs are broken with a space.
/// If the value had HTML entities, the decoded text is the base.
pub fn neutralize(value: &str) -> String {
    let mut current = if value.contains('&') && !hits(&entities::decode(value)).is_empty() {
        entities::decode(value)
    } else {
        value.to_owned()
    };
    for _ in 0..4 {
        let found = hits(&current);
        if found.is_empty() {
            return current;
        }
        current = apply(&current, found.into_iter().map(|(_, f)| f).collect());
    }
    if hits(&current).is_empty() {
        current
    } else {
        String::new()
    }
}

#[cfg(test)]
#[path = "detect_tests.rs"]
mod tests;
