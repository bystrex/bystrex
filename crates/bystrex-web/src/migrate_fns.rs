//! Functions for templates migrated by `bystrex migrate template`: truthiness and comparison by
//! PHP rules, key → value iteration, `t()` phrases and edit area
//! identifiers.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use minijinja::value::{Kwargs, ValueKind};
use minijinja::{Environment, Error, State, Value};

/// Element field labels `IBLOCK_FIELD_<CODE>`: Bystrex's own texts.
const FIELDS: &[(&str, &str, &str)] = &[
    ("ID", "Номер", "ID"),
    ("CODE", "Символьный код", "Code"),
    ("XML_ID", "Внешний код", "External ID"),
    ("EXTERNAL_ID", "Внешний код", "External ID"),
    ("NAME", "Название", "Name"),
    ("TAGS", "Теги", "Tags"),
    ("SORT", "Порядок", "Sort order"),
    ("ACTIVE", "Активность", "Active"),
    ("PREVIEW_TEXT", "Анонс", "Preview"),
    ("PREVIEW_TEXT_TYPE", "Формат анонса", "Preview format"),
    ("PREVIEW_PICTURE", "Картинка анонса", "Preview image"),
    ("DETAIL_TEXT", "Подробный текст", "Full text"),
    (
        "DETAIL_TEXT_TYPE",
        "Формат подробного текста",
        "Full text format",
    ),
    ("DETAIL_PICTURE", "Подробная картинка", "Full image"),
    ("DATE_ACTIVE_FROM", "Показывать с", "Visible from"),
    ("ACTIVE_FROM", "Показывать с", "Visible from"),
    ("DATE_ACTIVE_TO", "Показывать до", "Visible until"),
    ("ACTIVE_TO", "Показывать до", "Visible until"),
    ("SHOW_COUNTER", "Просмотры", "Views"),
    ("SHOW_COUNTER_START", "Первый просмотр", "First view"),
    ("IBLOCK_TYPE_ID", "Тип инфоблока", "Iblock type"),
    ("IBLOCK_ID", "Инфоблок", "Iblock"),
    ("IBLOCK_CODE", "Код инфоблока", "Iblock code"),
    ("IBLOCK_NAME", "Название инфоблока", "Iblock name"),
    ("IBLOCK_SECTION_ID", "Раздел", "Section"),
    ("DATE_CREATE", "Создан", "Created"),
    ("CREATED_BY", "Автор", "Author"),
    ("TIMESTAMP_X", "Изменён", "Modified"),
    ("MODIFIED_BY", "Кем изменён", "Modified by"),
];

fn builtin(code: &str, lang: &str) -> Option<&'static str> {
    let field = code.strip_prefix("IBLOCK_FIELD_")?;
    let (_, ru, en) = FIELDS.iter().find(|(c, _, _)| *c == field)?;
    Some(if lang == "ru" { ru } else { en })
}

/// Truthiness by PHP rules: `"0"`, `""`, `0`, an empty array, `null` are false.
pub fn truthy(v: &Value) -> bool {
    match v.kind() {
        ValueKind::Undefined | ValueKind::None => false,
        ValueKind::String => v.as_str().is_some_and(|s| !s.is_empty() && s != "0"),
        ValueKind::Seq | ValueKind::Map => v.len().is_some_and(|n| n > 0),
        _ => v.is_true(),
    }
}

/// A number from a string, if the whole string is a number (PHP 8 "numeric string").
fn numeric(s: &str) -> Option<f64> {
    let t = s.trim_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    if t.is_empty()
        || t.contains(['x', 'X'])
        || t.eq_ignore_ascii_case("inf")
        || t.to_ascii_lowercase().contains("nan")
    {
        return None;
    }
    t.parse::<f64>().ok().filter(|f| f.is_finite())
}

/// Loose `v == s` by PHP 8 rules with string `s`.
pub fn loose_eq(v: &Value, s: &str) -> bool {
    match v.kind() {
        ValueKind::Undefined | ValueKind::None => s.is_empty(),
        ValueKind::Bool => v.is_true() == (!s.is_empty() && s != "0"),
        ValueKind::Number => match (numeric(s), f64::try_from(v.clone())) {
            (Some(n), Ok(x)) => n == x,
            _ => v.to_string() == s,
        },
        ValueKind::String => {
            let t = v.as_str().unwrap_or_default();
            match (numeric(t), numeric(s)) {
                (Some(a), Some(b)) => a == b,
                _ => t == s,
            }
        }
        _ => false,
    }
}

/// A string by PHP rules: `null`/`false` → "", `true` → "1".
fn php_str(v: &Value) -> Value {
    match v.kind() {
        ValueKind::Undefined | ValueKind::None => Value::from(""),
        ValueKind::Bool => Value::from(if v.is_true() { "1" } else { "" }),
        ValueKind::String => v.clone(),
        _ => Value::from(v.to_string()),
    }
}

/// Key → value pairs for both a dictionary and a list (`foreach`); a non-array gives nothing.
fn pairs(v: &Value) -> Result<Value, Error> {
    let mut out = Vec::new();
    match v.kind() {
        ValueKind::Map => {
            for key in v.try_iter()? {
                let value = v.get_item(&key)?;
                out.push(Value::from(vec![key, value]));
            }
        }
        ValueKind::Seq => {
            for (i, value) in v.try_iter()?.enumerate() {
                out.push(Value::from(vec![Value::from(i), value]));
            }
        }
        _ => {}
    }
    Ok(Value::from(out))
}

/// Template folder phrases: `lang/<language>.toml` next to `template.html`.
#[derive(Default)]
struct Phrases(HashMap<String, Arc<toml::Table>>);

fn load(dirs: &[PathBuf], template: &str, lang: &str) -> toml::Table {
    let folder = Path::new(template).parent().unwrap_or(Path::new(""));
    for dir in dirs {
        let path = dir.join(folder).join("lang").join(format!("{lang}.toml"));
        if let Ok(text) = std::fs::read_to_string(&path) {
            match text.parse::<toml::Table>() {
                Ok(table) => return table,
                Err(error) => tracing::warn!(%error, path = %path.display(), "фразы не разобраны"),
            }
        }
    }
    toml::Table::new()
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// `t("CODE", COUNT=5)`: a template or built-in phrase, `#COUNT#` → the value.
/// Substituted values are escaped unless marked safe.
fn t(state: &mut State, dirs: &[PathBuf], code: &str, kwargs: &Kwargs) -> Result<Value, Error> {
    let lang = state
        .lookup("site")
        .and_then(|s| s.get_attr("lang").ok())
        .and_then(|l| l.as_str().map(str::to_owned))
        .filter(|l| !l.is_empty() && l.len() <= 8 && l.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or_else(|| "ru".to_owned());
    let template = state.name().to_owned();
    let key = format!("{template}\u{0}{lang}");
    let cache = state.get_or_insert_extension_with(Phrases::default);
    let table = cache
        .0
        .entry(key)
        .or_insert_with(|| Arc::new(load(dirs, &template, &lang)))
        .clone();
    let mut text = table
        .get(code)
        .and_then(|v| v.as_str())
        // The phrase text is the template author's markup, like the template itself.
        .map(str::to_owned)
        .or_else(|| builtin(code, &lang).map(str::to_owned))
        .unwrap_or_default();
    for name in kwargs.args() {
        let value: Value = kwargs.get(name)?;
        let shown = if value.is_safe() {
            value.to_string()
        } else {
            escape(&value.to_string())
        };
        text = text.replace(&format!("#{name}#"), &shown);
    }
    kwargs.assert_all_used()?;
    Ok(Value::from_safe_string(text))
}

/// The edit area prefix of an inclusion: `bx_<crc32("bitrix:<name>_<N>")>`.
pub fn area_prefix(name: &str, index: u32) -> String {
    let component = bystrex_core::layout::core_component(name);
    let key = format!("bitrix:{component}_{index}");
    format!("bx_{}", crc32fast::hash(key.as_bytes()))
}

/// The inclusion number of block `name` on the page, starting from one.
#[derive(Default)]
struct Includes(HashMap<String, u32>);

pub fn next_include(state: &mut State, name: &str) -> u32 {
    let counts = state.get_or_insert_extension_with(Includes::default);
    let n = counts.0.entry(name.to_owned()).or_default();
    *n += 1;
    *n
}

/// `edit_area_id(item)`: the record wrapper identifier `bx_<crc>_<ID>`.
fn edit_area_id(state: &State, item: &Value) -> String {
    let prefix = state
        .lookup("bx_component")
        .and_then(|c| c.get_attr("area").ok())
        .and_then(|a| a.as_str().map(str::to_owned))
        .unwrap_or_else(|| "bx_0".to_owned());
    let id = item
        .get_attr("ID")
        .ok()
        .filter(|v| !v.is_undefined() && !v.is_none())
        .map(|v| v.to_string())
        .unwrap_or_default();
    let id: String = id.chars().filter(char::is_ascii_alphanumeric).collect();
    format!("{prefix}_{id}")
}

/// The current UTC year, the old footer's `date("Y")`: `&copy; 2026`.
fn year() -> i64 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    year_of_days(i64::try_from(secs / 86_400).unwrap_or(0))
}

/// The Gregorian calendar year from days since 1970-01-01.
fn year_of_days(days: i64) -> i64 {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    yoe + era * 400 + i64::from(mp >= 10)
}

pub fn register(env: &mut Environment<'static>, dirs: Vec<PathBuf>) {
    env.add_test("bx_truthy", |v: &Value| truthy(v));
    env.add_test("bx_array", |v: &Value| {
        matches!(v.kind(), ValueKind::Seq | ValueKind::Map)
    });
    env.add_test("bx_eq", |v: &Value, s: &str| loose_eq(v, s));
    env.add_filter("bx_str", |v: &Value| php_str(v));
    env.add_filter("bx_pairs", |v: &Value| pairs(v));
    env.add_function(
        "t",
        move |state: &mut State, code: String, kwargs: Kwargs| t(state, &dirs, &code, &kwargs),
    );
    env.add_function("edit_area_id", |state: &State, item: &Value| {
        edit_area_id(state, item)
    });
    env.add_function("bx_year", year);
}

#[cfg(test)]
mod tests {
    use super::{area_prefix, loose_eq, year, year_of_days};
    use minijinja::Value;

    #[test]
    fn year_by_days() {
        assert_eq!(year_of_days(0), 1970);
        assert_eq!(year_of_days(364), 1970);
        assert_eq!(year_of_days(365), 1971);
        // 2024-02-29, 2024-12-31, 2025-01-01.
        assert_eq!(year_of_days(19_782), 2024);
        assert_eq!(year_of_days(20_088), 2024);
        assert_eq!(year_of_days(20_089), 2025);
        assert!(year() >= 2025);
    }

    #[test]
    fn loose_equality_like_php8() {
        assert!(loose_eq(&Value::from(true), "N"));
        assert!(loose_eq(&Value::from(true), "Y"));
        assert!(!loose_eq(&Value::from(false), "N"));
        assert!(loose_eq(&Value::from(false), "0"));
        assert!(loose_eq(&Value::from(()), ""));
        assert!(!loose_eq(&Value::from(()), "0"));
        assert!(loose_eq(&Value::UNDEFINED, ""));
        assert!(loose_eq(&Value::from(5), "5.0"));
        assert!(!loose_eq(&Value::from(0), "abc"));
        assert!(loose_eq(&Value::from("1e1"), "10"));
        assert!(!loose_eq(&Value::from("abc"), "ABC"));
        assert!(!loose_eq(&Value::from(vec![1]), "1"));
    }

    #[test]
    fn area_ids_match_reference() {
        // The first and second inclusion of `news.list`.
        assert_eq!(area_prefix("bx:news.list", 1), "bx_3218110189");
        assert_eq!(area_prefix("news.list", 2), "bx_651765591");
    }
}
