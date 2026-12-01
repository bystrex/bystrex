//! Cases from `fixtures/compat/template-data.json`.

use serde_json::Value;

use super::dates::DateTime;
use super::text::{
    edit_area_id, escape_ex, escape_seo, escape_std, plural, text_to_html, unescape,
};

fn fixture() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/compat/template-data.json"
    );
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}"))
}

fn cases<'a>(v: &'a Value, path: &[&str]) -> &'a Vec<Value> {
    let mut v = v;
    for key in path {
        v = &v[*key];
    }
    v.as_array()
        .unwrap_or_else(|| panic!("no {path:?} in the fixture"))
}

fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

#[test]
fn escaping() {
    let f = fixture();
    for c in cases(&f, &["escaping_cases", "ex"]) {
        assert_eq!(escape_ex(s(c, "in")), s(c, "out"), "{c}");
    }
    for c in cases(&f, &["escaping_cases", "std"]) {
        assert_eq!(escape_std(s(c, "in")), s(c, "out"), "{c}");
    }
    // Selective escaping leaves other entities alone.
    assert_eq!(
        escape_ex("&#169; &nbsp; &#x27;"),
        "&#169; &nbsp; &amp;#x27;"
    );
}

#[test]
fn unescape_is_one_pass_inverse() {
    for s in ["a < b & \"c\" > d", "&lt;already&gt;", "plus & minus"] {
        assert_eq!(unescape(&escape_std(s)), s);
    }
    assert_eq!(unescape("&amp;lt;b&amp;gt;"), "&lt;b&gt;");
    assert_eq!(
        unescape("O&#039;Neil &#39;x&#39; &nbsp;&"),
        "O'Neil 'x' &nbsp;&"
    );
}

#[test]
fn seo_escaping_keeps_entities() {
    assert_eq!(escape_seo("Sale & discounts"), "Sale &amp; discounts");
    assert_eq!(escape_seo("a &amp; b"), "a &amp; b");
    assert_eq!(
        escape_seo("Sale & discounts <2026>"),
        "Sale &amp; discounts &lt;2026&gt;"
    );
    assert_eq!(escape_seo("it's \"q\""), "it's &quot;q&quot;");
    assert_eq!(escape_seo("&#169; &x; & ;"), "&#169; &x; &amp; ;");
    // An unterminated "entity" is a plain ampersand.
    assert_eq!(escape_seo("&lt<script>"), "&amp;lt&lt;script&gt;");
}

#[test]
fn text_to_html_cases() {
    let f = fixture();
    for c in cases(&f, &["text_to_html_cases", "cases"]) {
        assert_eq!(text_to_html(s(c, "in")), s(c, "out"), "{c}");
    }
}

#[test]
fn edit_areas() {
    let f = fixture();
    for c in cases(&f, &["edit_area_ids", "cases"]) {
        let n = u32::try_from(c["n"].as_u64().unwrap_or_default()).unwrap_or_default();
        let id = c["id"].as_i64().unwrap_or_default();
        assert_eq!(edit_area_id(s(c, "component"), n, id), s(c, "area"), "{c}");
    }
}

#[test]
fn plurals() {
    let f = fixture();
    for c in cases(&f, &["plural_cases", "cases"]) {
        let n = c["n"].as_u64().unwrap_or_default();
        let element = format!("{n} {}", plural(n, "элемент", "элемента", "элементов"));
        let product = format!("{n} {}", plural(n, "товар", "товара", "товаров"));
        assert_eq!(element, s(c, "element"));
        assert_eq!(product, s(c, "product"));
    }
}

#[test]
fn date_formats() {
    let f = fixture();
    let date = DateTime::parse("2026-03-08 14:05:00").unwrap_or_else(|| panic!("date"));
    for c in cases(&f, &["date_format_cases", "cases"]) {
        assert_eq!(date.format(s(c, "format")), s(c, "out"), "{c}");
    }
    assert_eq!(
        DateTime::parse("2026-03-08T14:05").map(|d| d.full()),
        Some("08.03.2026 14:05:00".to_owned())
    );
    assert_eq!(DateTime::parse("08.03.2026"), None);
}

#[test]
fn site_dates_and_unix_roundtrip() {
    let d = DateTime::parse_site("08.03.2026 14:05").unwrap();
    assert_eq!(d.full(), "08.03.2026 14:05:00");
    assert_eq!(
        DateTime::parse_site("8.3.2026").unwrap().full(),
        "08.03.2026 00:00:00"
    );
    for bad in [
        "31.02.2026",
        "29.02.2025",
        "01.13.2026",
        "1.1",
        "01.01.2026 24:00",
        "x",
        "01.01.2026 1:2:3:4",
    ] {
        assert!(DateTime::parse_site(bad).is_none(), "{bad}");
    }
    assert!(DateTime::parse_site("29.02.2024").is_some());
    assert_eq!(d.unix(), 1_772_978_700);
    assert_eq!(DateTime::from_unix(d.unix()), d);
    assert_eq!(DateTime::from_unix(0).full(), "01.01.1970 00:00:00");
    assert_eq!(DateTime::from_unix(-1).full(), "31.12.1969 23:59:59");
}
