#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `bystrex migrate plugin`: `init.php` yields a draft plugin
//! the site loads, and `bystrex check` shows the remaining places (BX806).

use std::path::{Path, PathBuf};
use std::process::Command;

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
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/legacy/plugin/init.php")
}

#[test]
fn init_php_becomes_loadable_draft_with_migrate_marks() {
    let tmp = tempfile::tempdir().unwrap();
    let (code, out) = bystrex(tmp.path(), &["init", "site"]);
    assert_eq!(code, Some(0), "{out}");
    let site = tmp.path().join("site");
    let php = fixture();
    let php = php.to_str().unwrap();

    let (code, out) = bystrex(&site, &["migrate", "plugin", php, "--json"]);
    assert_eq!(code, Some(1), "MIGRATE places remain: {out}");
    let report: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(report["summary"]["handlers"], 4, "{report}");
    assert_eq!(report["summary"]["blockers"], 4, "{report}");

    let draft = std::fs::read_to_string(site.join("local/php_interface/init.js")).unwrap();
    assert!(draft.contains("AddEventHandler(\"iblock\", \"OnBeforeIBlockElementUpdate\""));
    let notes = std::fs::read_to_string(site.join("MIGRATION.md")).unwrap();
    assert!(notes.contains("Task for the AI agent"), "{notes}");

    // The draft loads: no errors, only warnings about what was not migrated.
    let (code, out) = bystrex(&site, &["check", "--json"]);
    let check: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(check["errors"], 0, "{out}");
    assert_eq!(code, Some(0), "{out}");
    let marks = check["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == "BX806")
        .count();
    assert_eq!(marks, draft.matches("// MIGRATE:").count(), "{out}");

    // A repeat without --force does not overwrite a draft that is being edited.
    let (code, out) = bystrex(&site, &["migrate", "plugin", php]);
    assert_eq!(code, Some(1));
    assert!(out.contains("already exists"), "{out}");
}

/// Attack: a file name with an upward path does not put the draft outside the site.
#[test]
fn draft_name_cannot_escape_project() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(bystrex(tmp.path(), &["init", "site"]).0, Some(0));
    let site = tmp.path().join("site");
    let evil = tmp.path().join("..evil.php");
    std::fs::write(
        &evil,
        "<?php AddEventHandler('iblock', 'OnAfterIBlockElementAdd', 'h');",
    )
    .unwrap();
    let (code, out) = bystrex(&site, &["migrate", "plugin", evil.to_str().unwrap()]);
    assert_ne!(code, Some(0), "{out}");
    assert!(out.contains("file name"), "{out}");
    let big = tmp.path().join("big.php");
    std::fs::write(&big, vec![b' '; 5 * 1024 * 1024]).unwrap();
    let (code, out) = bystrex(&site, &["migrate", "plugin", big.to_str().unwrap()]);
    assert_ne!(code, Some(0));
    assert!(out.contains("larger than"), "{out}");
}
