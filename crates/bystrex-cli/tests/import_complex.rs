#![allow(clippy::unwrap_used, clippy::expect_used)]
//! A complex component template in `code` records: the folder
//! `components/bitrix/news/<template>/` with pages `news.php`, `detail.php`…
//! is migrated on import once, with pages, phrases and nested
//! templates `bitrix/news.list/…`.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

fn bystrex(dir: &Path, args: &[&str]) -> (Option<i32>, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_bystrex"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.code(), text)
}

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/legacy/news/press")
}

/// Fixture files as `code` records under `prefix`.
fn records(dir: &Path, rel: &str, prefix: &str, out: &mut Vec<Value>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        let rel = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        if path.is_dir() {
            records(&path, &rel, prefix, out);
        } else {
            let text = std::fs::read_to_string(&path).unwrap();
            out.push(json!({ "kind": "code", "path": format!("{prefix}/{rel}"), "text": text }));
        }
    }
}

fn import(site: &Path, records: Vec<Value>) -> (Option<i32>, String) {
    let file = site.join("export.json");
    let doc = json!({ "manifest": { "format": 1, "source": "synthetic" }, "records": records });
    std::fs::write(&file, serde_json::to_vec(&doc).unwrap()).unwrap();
    bystrex(site, &["import", "export.json"])
}

#[test]
fn complex_template_converted_once_with_nested_templates() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(bystrex(tmp.path(), &["init", "site"]).0, Some(0));
    let site = tmp.path().join("site");
    let mut list = Vec::new();
    let prefix = "/local/templates/main/components/bitrix/news/press";
    records(&fixture(), "", prefix, &mut list);
    let (code, out) = import(&site, list);
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(out.matches("Template news/press →").count(), 1, "{out}");

    let dir = site.join("local/templates/main/components/bx/news/press");
    for page in ["news.html", "section.html", "detail.html", "lang/ru.toml"] {
        assert!(dir.join(page).is_file(), "{page}\n{out}");
    }
    let detail = std::fs::read_to_string(dir.join("detail.html")).unwrap();
    assert!(detail.contains("block(\"bx:news.detail\""), "{detail}");
    let cards = dir.join("bx/news.list/cards/template.html");
    assert!(cards.is_file(), "{out}");
    let notes = std::fs::read_to_string(site.join("MIGRATION.md")).unwrap();
    assert_eq!(
        notes.matches("## Template news/press").count(),
        1,
        "{notes}"
    );

    let (code, out) = bystrex(&site, &["check", "--json"]);
    let check: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(check["errors"], 0, "{out}");
    assert_eq!(code, Some(0), "{out}");
}

/// Attack: a complex template page with a foreign folder name or without
/// complex template pages is not migrated and writes nothing outside the block folder.
#[test]
fn hostile_complex_folders_are_not_converted() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(bystrex(tmp.path(), &["init", "site"]).0, Some(0));
    let site = tmp.path().join("site");
    let page = "<p><?=$arResult[\"FOLDER\"]?></p>";
    let records = [
        "/local/templates/main/components/bitrix/news/..x/detail.php",
        "/local/templates/main/components/bitrix/news/a b/detail.php",
        "/local/templates/../components/bitrix/news/ok/detail.php",
        "/local/templates/main/components/bitrix/news/only/evil.php",
    ]
    .iter()
    .map(|path| json!({ "kind": "code", "path": path, "text": page }))
    .collect();
    let (_, out) = import(&site, records);
    let news = site.join("local/templates/main/components/bx/news");
    let made: Vec<_> = std::fs::read_dir(&news)
        .map(|d| d.map(|e| e.unwrap().file_name()).collect())
        .unwrap_or_default();
    assert!(made.is_empty(), "{made:?}\n{out}");
    assert!(!site.join("local/components").exists(), "{out}");
}
