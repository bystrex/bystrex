//! Text filters for migrated templates: `bx_js` (`CUtil::JSEscape`),
//! `bx_urlencode` (`urlencode`, `rawurlencode`) and `bx_date`
//! (`FormatDate(format, MakeTimeStamp(date))`).

use bystrex_core::compat::dates::DateTime;
use minijinja::value::{Value, ValueKind};
use minijinja::Environment;

fn text(v: &Value) -> String {
    match v.kind() {
        ValueKind::Undefined | ValueKind::None => String::new(),
        ValueKind::Bool => if v.is_true() { "1" } else { "" }.to_owned(),
        _ => v.as_str().map_or_else(|| v.to_string(), str::to_owned),
    }
}

/// A string for a quoted JS literal. The JS value is the same as with
/// `CUtil::JSEscape`, but `<`, `>`, `&`, `"` and `'` are written as `\uXXXX`:
/// the output is safe both in `<script>` and in an HTML attribute.
pub fn js(v: &Value) -> Value {
    let s = text(v);
    let mut out = String::with_capacity(s.len() + 8);
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\u0027"),
            '"' => out.push_str("\\u0022"),
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str("\\n");
            }
            '\n' | '\u{2028}' => out.push_str("\\n"),
            '\u{2029}' => out.push(' '),
            '*' if chars.peek() == Some(&'/') => out.push_str("*\\"),
            c => out.push(c),
        }
    }
    Value::from_safe_string(out)
}

/// PHP `urlencode`: a space becomes `+`; `rawurlencode` (`raw`): a space becomes `%20`, `~` as is.
pub fn urlencode(v: &Value, raw: Option<bool>) -> Value {
    let raw = raw.unwrap_or(false);
    let mut out = String::new();
    for b in text(v).bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(char::from(b)),
            b'~' if raw => out.push('~'),
            b' ' if !raw => out.push('+'),
            b => out.push_str(&format!("%{b:02X}")),
        }
    }
    Value::from_safe_string(out)
}

/// A site date (`DD.MM.YYYY[ HH:MI:SS]`) or a database date in PHP `date` format;
/// an unrecognized one gives empty.
pub fn date(v: &Value, format: Option<&str>) -> String {
    let s = text(v);
    DateTime::parse_site(&s)
        .or_else(|| DateTime::parse(&s))
        .map(|d| d.format(format.unwrap_or("d.m.Y")))
        .unwrap_or_default()
}

pub fn register(env: &mut Environment<'static>) {
    env.add_filter("bx_js", |v: &Value| js(v));
    env.add_filter("bx_urlencode", |v: &Value, raw: Option<bool>| {
        urlencode(v, raw)
    });
    env.add_filter("bx_date", |v: &Value, f: Option<String>| {
        date(v, f.as_deref())
    });
}

#[cfg(test)]
mod tests {
    use super::{date, js, urlencode};
    use minijinja::Value;

    #[test]
    fn js_escape() {
        let v = Value::from("a'b\"c\\d</script>\r\ne*/&\u{2028}");
        assert_eq!(
            js(&v).to_string(),
            "a\\u0027b\\u0022c\\\\d\\u003c/script\\u003e\\ne*\\/\\u0026\\n"
        );
    }

    #[test]
    fn url_encode() {
        let v = Value::from("Привет мир~/?&=");
        assert_eq!(
            urlencode(&v, None).to_string(),
            "%D0%9F%D1%80%D0%B8%D0%B2%D0%B5%D1%82+%D0%BC%D0%B8%D1%80%7E%2F%3F%26%3D"
        );
        assert_eq!(
            urlencode(&Value::from("a b~"), Some(true)).to_string(),
            "a%20b~"
        );
    }

    #[test]
    fn dates() {
        assert_eq!(
            date(&Value::from("08.03.2026 14:05:00"), Some("j F Y")),
            "8 марта 2026"
        );
        assert_eq!(
            date(&Value::from("2026-03-08"), Some("d.m.Y")),
            "08.03.2026"
        );
        assert_eq!(date(&Value::from("yesterday"), Some("d.m.Y")), "");
    }
}
