//! Search page addresses: request parameters as
//! `$_GET`, encoding as `urlencode`, and `GetCurPageParam`: the current
//! page with the new parameter first and the other request parameters after it.

use bystrex_core::compat::text::escape_std;
use percent_encoding::percent_decode_str;

/// Request parameters, decoded: `+` is a space, `%XX` is a byte.
pub struct Query {
    pairs: Vec<(String, String)>,
}

/// No more parameters are parsed: a long request tail is dropped.
const MAX_PAIRS: usize = 100;
/// A longer request remainder is not carried into links.
const MAX_REST: usize = 2000;

fn decode(text: &str) -> String {
    percent_decode_str(&text.replace('+', " "))
        .decode_utf8_lossy()
        .into_owned()
}

impl Query {
    pub fn parse(raw: &str) -> Self {
        let pairs = raw
            .split('&')
            .filter(|p| !p.is_empty())
            .take(MAX_PAIRS)
            .map(|p| {
                let (k, v) = p.split_once('=').unwrap_or((p, ""));
                (decode(k), decode(v))
            })
            .filter(|(k, _)| !k.is_empty())
            .collect();
        Self { pairs }
    }

    /// The parameter value; on repeat, the last one, as in PHP.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.pairs
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    /// The other parameters re-encoded, without `kill` (case-insensitive),
    /// navigation and service ones (`sessid`, `PHPSESSID`, …): they do not
    /// carry over to page links. A repeat stays in the first one's place, with the
    /// last one's value, as in `$_GET`.
    pub fn rest(&self, kill: &[&str]) -> String {
        let mut seen: Vec<&str> = Vec::new();
        let mut out: Vec<String> = Vec::new();
        for (key, _) in &self.pairs {
            let dropped = kill
                .iter()
                .chain(super::nav::DROP)
                .any(|d| d.eq_ignore_ascii_case(key));
            if dropped || seen.contains(&key.as_str()) {
                continue;
            }
            seen.push(key);
            let value = self.get(key).unwrap_or_default();
            out.push(format!("{}={}", urlencode(key), urlencode(value)));
        }
        let rest = out.join("&");
        // A foreign long tail would repeat in every page link.
        if rest.len() > MAX_REST {
            String::new()
        } else {
            rest
        }
    }
}

/// Encoding as PHP's `urlencode`: letters, digits and `-_.` stay, a space becomes
/// `+`, the rest becomes `%XX`.
pub fn urlencode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(char::from(b)),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The current page with parameter `param` first and the other parameters
/// of request `rest` ([`Query::rest`]). The path is escaped; parameters are encoded,
/// so the address can be inserted into an attribute as is.
pub fn cur_page_param(path: &str, rest: &str, param: &str) -> String {
    let path = escape_std(path);
    match (param.is_empty(), rest.is_empty()) {
        (true, true) => path,
        (true, false) => format!("{path}?{rest}"),
        (false, true) => format!("{path}?{param}"),
        (false, false) => format!("{path}?{param}&{rest}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_like_php() {
        assert_eq!(urlencode("a b-_.~"), "a+b-_.%7E");
        assert_eq!(urlencode("акции"), "%D0%B0%D0%BA%D1%86%D0%B8%D0%B8");
        assert_eq!(urlencode("<\"&'>"), "%3C%22%26%27%3E");
    }

    #[test]
    fn current_page_with_new_param_first() {
        let q =
            Query::parse("q=%D1%81%D0%BA+x&tags=a&sessid=s&PAGEN_1=2&Tags=b&utm=%3Cx%3E&q=last");
        assert_eq!(q.get("q"), Some("last"));
        assert_eq!(q.get("tags"), Some("a"));
        let rest = q.rest(&["tags"]);
        assert_eq!(
            cur_page_param("/search/", &rest, "tags=n"),
            "/search/?tags=n&q=last&utm=%3Cx%3E"
        );
        assert_eq!(cur_page_param("/a\"b/", "", ""), "/a&quot;b/");
        let long = format!("x={}", "y".repeat(3000));
        assert_eq!(Query::parse(&long).rest(&[]), "");
    }
}
