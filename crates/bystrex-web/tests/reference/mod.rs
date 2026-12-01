//! Checking component data against the `fixtures/compat/template-data.json` cases:
//! a site with the `fixtures/template-site.json` set and a comparison with tolerances.
#![allow(dead_code)]

use std::path::PathBuf;

use bystrex_core::Project;
use bystrex_db::{project_import, Db};
use serde_json::{Map, Value};
use tempfile::TempDir;

pub fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn fixture() -> Value {
    let path = repo().join("fixtures/compat/template-data.json");
    let text = std::fs::read_to_string(&path).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// An empty site at `https://example.test` with the set imported.
pub async fn site() -> (TempDir, Db, Project) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("bystrex.toml"),
        "[site]\nname = \"Test\"\nbase_url = \"https://example.test\"\n",
    )
    .unwrap();
    let db = Db::memory().await.unwrap();
    let file = repo().join("fixtures/template-site.json");
    let outcome = project_import::import_file(&db, dir.path(), &file, None)
        .await
        .unwrap();
    assert_eq!(outcome.report.error_count, 0, "{:?}", outcome.report.errors);
    let project = Project::load(dir.path()).unwrap();
    (dir, db, project)
}

/// Differences the comparison skips. Service numbers and timestamps
/// absent from the open format, and case placeholders.
pub fn ignored(path: &str, key: &str) -> bool {
    let key = key.trim_start_matches('~');
    let in_meta = path.contains("PROPERTIES.") && path.matches('.').count() <= 3;
    let in_file = path.contains("PICTURE") || path.contains("FILE_VALUE");
    match key {
        // Property value numbers are internal; Bystrex has its own.
        "PROPERTY_VALUE_ID" | "TABLE_NAME" => true,
        // Edit links in the cases are descriptions, checked separately.
        "EDIT_LINK" | "DELETE_LINK" => true,
        // Navigation in the cases is placeholders; checked in `nav.rs`.
        "NAV_STRING" | "NAV_PARAM" => true,
        "NAV_RESULT" => path.is_empty(),
        // The infoblock, property and file modification time is not in the migration format.
        "TIMESTAMP_X" => in_meta || in_file || path.is_empty() || path == "IBLOCK",
        // Property sort and file hash are Bystrex's own.
        "SORT" => in_meta && !path.contains("LINK_"),
        "EXTERNAL_ID" => in_file,
        _ => false,
    }
}

/// Known gaps in the cases.
pub const KNOWN_GAPS: &[&str] = &[];

pub fn is_empty_php(v: &Value) -> bool {
    matches!(v, Value::Array(a) if a.is_empty()) || matches!(v, Value::Object(m) if m.is_empty())
}

pub fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

/// Compares `actual` with a case; key order is checked where
/// templates rely on it (`ordered`).
pub fn diff(path: &str, want: &Value, got: &Value, out: &mut Vec<String>) {
    if KNOWN_GAPS.iter().any(|gap| path.ends_with(gap)) {
        return;
    }
    if is_empty_php(want) && is_empty_php(got) {
        return;
    }
    match (want, got) {
        (Value::Object(w), Value::Object(g)) => {
            for (key, wv) in w {
                if ignored(path, key) {
                    continue;
                }
                match g.get(key) {
                    Some(gv) => diff(&join(path, key), wv, gv, out),
                    None => out.push(format!("{}: no key", join(path, key))),
                }
            }
            for key in g.keys() {
                if !w.contains_key(key) && !ignored(path, key) {
                    out.push(format!("{}: extra key = {}", join(path, key), g[key]));
                }
            }
            if ordered(path) {
                let a: Vec<&String> = w.keys().filter(|k| g.contains_key(*k)).collect();
                let b: Vec<&String> = g.keys().filter(|k| w.contains_key(*k)).collect();
                if a != b {
                    out.push(format!("{path}: key order {b:?}, expected {a:?}"));
                }
            }
        }
        (Value::Array(w), Value::Array(g)) if w.len() == g.len() => {
            for (i, (wv, gv)) in w.iter().zip(g).enumerate() {
                diff(&format!("{path}[{i}]"), wv, gv, out);
            }
        }
        _ if want == got => {}
        (Value::String(w), Value::String(g)) if &english(w) == g => {}
        _ => out.push(format!("{path}: {got}, expected {want}")),
    }
}

/// The reference was recorded on a Russian site; Bystrex's own UI texts are English.
/// Translates those texts in an expected value; site data stays as recorded.
fn english(text: &str) -> String {
    const UI: &[(&str, &str)] = &[
        ("Разделы", "Sections"),
        ("Раздел", "Section"),
        ("Элементы", "Elements"),
        ("Элемент", "Element"),
        ("Все результаты", "All results"),
        (">Загрузить<", ">Download<"),
    ];
    match UI.iter().find(|(ru, _)| *ru == text) {
        Some((_, en)) => (*en).to_owned(),
        None => UI
            .iter()
            .filter(|(ru, _)| ru.starts_with('>'))
            .fold(text.to_owned(), |t, (ru, en)| t.replace(ru, en)),
    }
}

pub fn ordered(path: &str) -> bool {
    path.is_empty()
        || path.ends_with(']') && path.starts_with("ITEMS")
        || path.ends_with("DISPLAY_PROPERTIES")
        || path.ends_with("FIELDS")
}

pub fn given(component: &str) -> Map<String, Value> {
    match &fixture()["components"][component]["params"] {
        Value::Object(map) => map.clone(),
        _ => panic!("no parameters {component}"),
    }
}
