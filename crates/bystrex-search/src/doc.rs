//! Index document and text preparation.

use serde::Serialize;
use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DocKind {
    Element,
    Page,
}

impl DocKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DocKind::Element => "element",
            DocKind::Page => "page",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "element" => Some(DocKind::Element),
            "page" => Some(DocKind::Page),
            _ => None,
        }
    }
}

/// What is indexed: an infoblock element or a page from `pages/`.
#[derive(Debug, Clone)]
pub struct IndexDoc {
    pub kind: DocKind,
    /// Element `id` in the database; 0 for pages.
    pub id: i64,
    /// Infoblock code; an empty string for pages.
    pub iblock: String,
    /// The element's section and all its ancestors.
    pub sections: Vec<i64>,
    pub title: String,
    /// Text for full-text search; HTML tags are stripped.
    pub text: String,
    /// URL on the site; without a URL the document is not searchable but still takes part in the filter.
    pub url: Option<String>,
    pub sort: i64,
    /// Active from, Unix seconds; 0 means not set.
    pub date: i64,
    /// Active to, Unix seconds; 0 means not set.
    pub until: i64,
    /// Change date for search (`DATE_CHANGE`), Unix seconds: the start of
    /// activity, or the last edit time without it; 0 means not set.
    pub changed: i64,
    /// Tags (`TAGS`) as originally written.
    pub tags: Vec<String>,
    pub props: Map<String, Value>,
}

/// Text without HTML tags and with the main entities expanded.
pub fn strip_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' if in_tag => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// Current time in Unix seconds: activity dates are compared with it.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// `2026-03-01`, `2026-03-01T10:00:00` or `2026-03-01 10:00:00` → Unix seconds (UTC).
/// An unrecognized date is 0.
pub fn timestamp(text: &str) -> i64 {
    let num = |range: std::ops::Range<usize>| text.get(range).and_then(|s| s.parse::<i64>().ok());
    let (Some(y), Some(m), Some(d)) = (num(0..4), num(5..7), num(8..10)) else {
        return 0;
    };
    let (hh, mm, ss) = (
        num(11..13).unwrap_or(0),
        num(14..16).unwrap_or(0),
        num(17..19).unwrap_or(0),
    );
    // Days since 1970-01-01 in the proleptic Gregorian calendar.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    days * 86_400 + hh * 3600 + mm * 60 + ss
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_text() {
        assert_eq!(timestamp("1970-01-02"), 86_400);
        assert_eq!(timestamp("2026-01-15T10:00:00"), 1_768_471_200);
        assert_eq!(timestamp("yesterday"), 0);
        assert_eq!(strip_html("<p>We &amp; you</p>"), " We & you ");
    }
}
