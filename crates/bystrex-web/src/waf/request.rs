//! Checking request parts: address parameters, cookies, the form body, JSON and
//! `multipart/form-data` text fields (files are not checked). Returns
//! findings and, if the reaction changes data, a new version of the part.

use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde_json::{Map, Value};

use super::detect::{self, Kind};

/// What to do with a dangerous value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Break dangerous constructs with a space.
    Filter,
    /// Replace the value with an empty string.
    Clear,
    /// Leave as is: only the log and the stop list.
    Keep,
}

impl Action {
    pub fn parse(code: &str) -> Self {
        match code {
            "clear" => Action::Clear,
            "none" => Action::Keep,
            _ => Action::Filter,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Action::Filter => "filter",
            Action::Clear => "clear",
            Action::Keep => "none",
        }
    }
}

/// A finding: the attack class, the variable name and the original value.
#[derive(Debug, Clone)]
pub struct Hit {
    pub kind: Kind,
    pub name: String,
    pub value: String,
}

/// Characters that stay in the value without encoding.
const KEEP: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

fn decode(text: &str) -> String {
    percent_decode_str(&text.replace('+', " "))
        .decode_utf8_lossy()
        .into_owned()
}

fn encode(text: &str) -> String {
    utf8_percent_encode(text, KEEP).to_string()
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    hay.get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

/// A `Content-Disposition` header parameter: `name="…"`, `filename="…"`.
fn param(header: &str, key: &str) -> Option<String> {
    header.split(';').skip(1).find_map(|p| {
        let (k, v) = p.trim().split_once('=')?;
        k.trim()
            .eq_ignore_ascii_case(key)
            .then(|| v.trim().trim_matches('"').to_owned())
    })
}

pub struct Scan {
    action: Action,
    pub hits: Vec<Hit>,
    /// The `sessid` token from the address or form, for the filter bypass right.
    pub sessid: Option<String>,
}

impl Scan {
    pub fn new(action: Action) -> Self {
        Self {
            action,
            hits: Vec::new(),
            sessid: None,
        }
    }

    /// Checks a value; `Some` means it must be replaced.
    fn value(&mut self, name: &str, value: &str) -> Option<String> {
        let kinds = detect::scan(value);
        if kinds.is_empty() {
            return None;
        }
        for kind in kinds {
            self.hits.push(Hit {
                kind,
                name: name.to_owned(),
                value: value.to_owned(),
            });
        }
        match self.action {
            Action::Filter => Some(detect::neutralize(value)),
            Action::Clear => Some(String::new()),
            Action::Keep => None,
        }
    }

    /// An `a=1&b=2` string from the address or form body; `Some` is the new string.
    pub fn urlencoded(&mut self, source: &str, text: &str) -> Option<String> {
        let mut changed = false;
        let pairs: Vec<String> = text
            .split('&')
            .map(|pair| {
                let (raw_key, raw_value) = match pair.split_once('=') {
                    Some((k, v)) => (k, Some(v)),
                    None => (pair, None),
                };
                let key = decode(raw_key);
                let value = raw_value.map(decode);
                if key == "sessid" {
                    self.sessid.clone_from(&value);
                }
                let name = format!("{source}[{key}]");
                let new_key = self.value(&name, &key);
                let new_value = value.as_deref().and_then(|v| self.value(&name, v));
                if new_key.is_none() && new_value.is_none() {
                    return pair.to_owned();
                }
                changed = true;
                let key = encode(&new_key.unwrap_or(key));
                match new_value.or(value) {
                    Some(v) => format!("{key}={}", encode(&v)),
                    None => key,
                }
            })
            .collect();
        changed.then(|| pairs.join("&"))
    }

    /// The `Cookie: a=1; b=2` header; `Some` is the new header.
    pub fn cookies(&mut self, header: &str) -> Option<String> {
        let mut changed = false;
        let pairs: Vec<String> = header
            .split(';')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(|pair| {
                let Some((name, raw)) = pair.split_once('=') else {
                    return pair.to_owned();
                };
                let value = percent_decode_str(raw).decode_utf8_lossy().into_owned();
                match self.value(&format!("COOKIE[{name}]"), &value) {
                    Some(new) => {
                        changed = true;
                        format!("{name}={}", encode(&new))
                    }
                    None => pair.to_owned(),
                }
            })
            .collect();
        changed.then(|| pairs.join("; "))
    }

    /// A JSON body; `Some` is the new body. Not JSON is not checked: the handler rejects it itself.
    pub fn json(&mut self, body: &[u8]) -> Option<Vec<u8>> {
        let mut value: Value = serde_json::from_slice(body).ok()?;
        if self.walk(&mut value, "JSON") {
            serde_json::to_vec(&value).ok()
        } else {
            None
        }
    }

    fn walk(&mut self, value: &mut Value, path: &str) -> bool {
        match value {
            Value::String(text) => match self.value(path, text) {
                Some(new) => {
                    *text = new;
                    true
                }
                None => false,
            },
            Value::Array(items) => {
                let mut changed = false;
                for (i, item) in items.iter_mut().enumerate() {
                    changed |= self.walk(item, &format!("{path}[{i}]"));
                }
                changed
            }
            Value::Object(map) => {
                let mut changed = false;
                let mut out = Map::new();
                for (key, mut item) in std::mem::take(map) {
                    let name = format!("{path}[{key}]");
                    changed |= self.walk(&mut item, &name);
                    let key = match self.value(&name, &key) {
                        Some(new) => {
                            changed = true;
                            new
                        }
                        None => key,
                    };
                    out.insert(key, item);
                }
                *map = out;
                changed
            }
            _ => false,
        }
    }

    /// A `multipart/form-data` body; `Some` is the new body. File parts are not touched.
    pub fn multipart(&mut self, body: &[u8], boundary: &str) -> Option<Vec<u8>> {
        let first = format!("--{boundary}");
        let next = format!("\r\n--{boundary}");
        let mut pos = find(body, first.as_bytes(), 0)? + first.len();
        let mut out = body[..pos].to_vec();
        let mut changed = false;
        while !body[pos..].starts_with(b"--") {
            let end = find(body, next.as_bytes(), pos)?;
            let part = &body[pos..end];
            match self.part(part) {
                Some(new) => {
                    changed = true;
                    out.extend_from_slice(&new);
                }
                None => out.extend_from_slice(part),
            }
            out.extend_from_slice(next.as_bytes());
            pos = end + next.len();
        }
        out.extend_from_slice(&body[pos..]);
        changed.then_some(out)
    }

    fn part(&mut self, part: &[u8]) -> Option<Vec<u8>> {
        let split = find(part, b"\r\n\r\n", 0)?;
        let head = std::str::from_utf8(&part[..split]).ok()?;
        let disposition = head
            .split("\r\n")
            .find(|l| l.to_ascii_lowercase().starts_with("content-disposition:"))?;
        if param(disposition, "filename").is_some() {
            return None;
        }
        let name = param(disposition, "name")?;
        let text = std::str::from_utf8(&part[split + 4..]).ok()?;
        if name == "sessid" {
            self.sessid = Some(text.to_owned());
        }
        let new = self.value(&format!("POST[{name}]"), text)?;
        let mut out = part[..split + 4].to_vec();
        out.extend_from_slice(new.as_bytes());
        Some(out)
    }
}

/// The boundary from `Content-Type: multipart/form-data; boundary=…`.
pub fn boundary(content_type: &str) -> Option<String> {
    let (kind, rest) = content_type.split_once(';')?;
    if !kind.trim().eq_ignore_ascii_case("multipart/form-data") {
        return None;
    }
    rest.split(';').find_map(|p| {
        let (k, v) = p.trim().split_once('=')?;
        k.eq_ignore_ascii_case("boundary")
            .then(|| v.trim_matches('"').to_owned())
            .filter(|b| !b.is_empty())
    })
}

#[cfg(test)]
#[path = "request_tests.rs"]
mod tests;
