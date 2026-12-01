#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The `code` record: the previous site's `/local/` is copied into `legacy/`,
//! and `init.php` is migrated right away into a draft plugin the site loads.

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

fn init_php() -> String {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/legacy/plugin/init.php");
    std::fs::read_to_string(path).unwrap()
}

const TEMPLATE: &str = r#"<?php foreach ($arResult["ITEMS"] as $arItem): ?>
<p><?= $arItem["NAME"] ?></p>
<?php endforeach; ?>
"#;

fn site() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(bystrex(tmp.path(), &["init", "site"]).0, Some(0));
    let site = tmp.path().join("site");
    (tmp, site)
}

fn import(site: &Path, records: Vec<Value>) -> (Option<i32>, String) {
    let file = site.join("export.json");
    let doc = json!({ "manifest": { "format": 1, "source": "synthetic" }, "records": records });
    std::fs::write(&file, serde_json::to_vec(&doc).unwrap()).unwrap();
    bystrex(site, &["import", "export.json"])
}

#[test]
fn local_code_is_copied_and_init_php_converted() {
    let (_tmp, site) = site();
    let template = "/local/templates/main/components/bitrix/news.list/.default/template.php";
    let (code, out) = import(
        &site,
        vec![
            json!({ "kind": "code", "path": "/local/php_interface/init.php", "text": init_php() }),
            json!({ "kind": "code", "path": template, "text": TEMPLATE }),
            json!({ "kind": "code", "path": "/local/php_interface/include/helpers.php", "text": "<?php" }),
        ],
    );
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("3 files"), "{out}");
    assert!(site.join("legacy/local/php_interface/init.php").is_file());
    assert!(site.join(format!("legacy{template}")).is_file());

    let draft = std::fs::read_to_string(site.join("local/php_interface/init.js")).unwrap();
    assert!(draft.contains("AddEventHandler(\"iblock\", \"OnBeforeIBlockElementUpdate\""));
    // An included file from a subfolder is only copied: it is migrated together with init.php.
    assert!(!site.join("local/php_interface/helpers.js").exists());
    let html = site.join("local/templates/main/components/bx/news.list/.default/template.html");
    let html = std::fs::read_to_string(&html).expect(&out);
    assert!(html.contains("arResult.ITEMS|bx_pairs"), "{html}");
    let notes = std::fs::read_to_string(site.join("MIGRATION.md")).unwrap();
    assert!(
        notes.contains("legacy/local/php_interface/init.php"),
        "{notes}"
    );
    assert!(notes.contains("Template news.list/.default"), "{notes}");

    // The site loads the draft; the copy in legacy/ is neither executed nor checked.
    let (code, out) = bystrex(&site, &["check", "--json"]);
    let check: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(check["errors"], 0, "{out}");
    assert_eq!(code, Some(0), "{out}");

    // A repeated import updates the copy but leaves the started draft alone.
    std::fs::write(site.join("local/php_interface/init.js"), "// editing\n").unwrap();
    let (code, out) = import(
        &site,
        vec![json!({ "kind": "code", "path": "/local/php_interface/init.php", "text": "<?php" })],
    );
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("already exists"), "{out}");
    let kept = std::fs::read_to_string(site.join("local/php_interface/init.js")).unwrap();
    assert_eq!(kept, "// editing\n");
    let copy = std::fs::read_to_string(site.join("legacy/local/php_interface/init.php")).unwrap();
    assert_eq!(copy, "<?php");
}

/// Attack: a `code` record path does not put a file outside `legacy/local/` or replace
/// site code; files that are too large are rejected and the rest of the import continues.
#[test]
fn code_paths_cannot_escape_legacy() {
    let (tmp, site) = site();
    let mut records: Vec<Value> = [
        "/local/../../evil.php",
        "/bitrix/php_interface/init.php",
        "local/php_interface/init.php",
        "/local/php_interface/..\\..\\evil.php",
        "/local/%2e%2e/evil.php",
        "/local/php_interface/a\nb.php",
    ]
    .iter()
    .map(|path| json!({ "kind": "code", "path": path, "text": "<?php" }))
    .collect();
    records.push(json!({
        "kind": "code",
        "path": "/local/big.php",
        "text": " ".repeat(bystrex_core::migrate_code::MAX_FILE + 1),
    }));
    records.push(json!({ "kind": "code", "path": "/local/ok.php", "text": "<?php" }));
    let (code, out) = import(&site, records);
    assert_eq!(code, Some(1), "errors in records: {out}");
    assert!(out.contains("Errors in records: 7"), "{out}");
    assert!(site.join("legacy/local/ok.php").is_file());
    assert!(!tmp.path().join("evil.php").exists());
    assert!(!site.join("evil.php").exists());
    assert!(!site.join("local/php_interface/init.js").exists());
    // A file outside php_interface does not become a draft plugin.
    assert!(!site.join("local/ok.js").exists());
}
