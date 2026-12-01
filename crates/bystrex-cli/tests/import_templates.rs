#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Template display conditions of the previous site from the `audit` record become
//! `[[site.template_rule]]` in `bystrex.toml`: folder pages
//! open in their own template, a repeated import does not duplicate rules,
//! and a foreign PHP condition is not migrated.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bystrex_cli::{commands, init};
use bystrex_core::config::Config;
use bystrex_core::sites::Condition;
use bystrex_web::probe::probe;
use bystrex_web::Mode;
use serde_json::{json, Value};

fn fixture() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/migrate.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

async fn import(dir: &Path, records: Vec<Value>) {
    let mut doc = fixture();
    doc["records"].as_array_mut().unwrap().extend(records);
    let file = dir.with_extension("export.json");
    std::fs::write(&file, doc.to_string()).unwrap();
    assert_eq!(
        commands::import(dir, &file, false).await.unwrap(),
        ExitCode::SUCCESS
    );
}

fn audit() -> Value {
    json!({"kind": "audit", "assignments": [
        {"template": "main", "condition": "", "sort": 100},
        {"template": "landing", "condition": "CSite::InDir('/promo/')", "sort": 1},
        {"template": "print", "condition": "$_GET['print']=='Y'", "sort": 2},
        // Attacks: a newline with a TOML section, escaping the templates folder, PHP code.
        {"template": "landing", "condition": "CSite::InDir('/x/\n[server]\nbind = \"0.0.0.0:80\"')", "sort": 3},
        {"template": "../../etc", "condition": "CSite::InDir('/etc/')", "sort": 4},
        {"template": "landing", "condition": "CSite::InDir('/a/') || eval($_GET['c'])", "sort": 5},
        {"template": "late", "condition": "CSite::InDir('/late/')", "sort": 500}
    ]})
}

#[tokio::test(flavor = "multi_thread")]
async fn template_conditions_become_site_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("site");
    init::bare(&dir, "https://site.test", "Site").unwrap();
    // The `landing` template is already migrated, `print` is not yet.
    copy_dir(
        &dir.join("local/templates/main"),
        &dir.join("local/templates/landing"),
    );
    let page = json!({"kind": "page", "path": "/promo/sale/", "title": "Promotion", "html": "<p>Discounts</p>"});
    import(&dir, vec![page.clone(), audit()]).await;

    let text = std::fs::read_to_string(dir.join("bystrex.toml")).unwrap();
    let config = Config::parse(&text).unwrap();
    let rules = &config.site().template_rule;
    assert_eq!(rules.len(), 1, "{text}");
    assert_eq!(rules[0].template, "landing");
    assert_eq!(rules[0].condition, Condition::Dir);
    assert_eq!(rules[0].value, "/promo/");
    assert_eq!(rules[0].sort, 1);
    // Other sections of the file are untouched; no foreign `[server]` appeared.
    assert!(text.contains("bind = \"127.0.0.1:8080\""), "{text}");
    assert!(!text.contains("0.0.0.0"), "{text}");
    assert_eq!(config.site().template(), "main");

    let migration = std::fs::read_to_string(dir.join("MIGRATION.md")).unwrap();
    for line in [
        "- [x] `landing` with condition `CSite::InDir('/promo/')` → rule",
        "- [ ] `print` with condition `$_GET['print']=='Y'` — move the template to `local/templates/print/`",
        "- [ ] `../../etc` with condition `CSite::InDir('/etc/')` — the condition is not migrated automatically",
        "— the condition is not migrated automatically",
        "- [x] `late` with condition `CSite::InDir('/late/')` — not shown",
    ] {
        assert!(migration.contains(line), "{line}\n{migration}");
    }
    assert!(
        !migration.contains("`main` without a condition"),
        "{migration}"
    );

    let state = commands::app_state(&dir, Mode::Serve).await.unwrap();
    let promo = probe(&state, "/promo/sale/").await.unwrap();
    assert_eq!(promo.status, 200, "{}", promo.body);
    assert!(
        promo.body.contains("/local/templates/landing/"),
        "{}",
        promo.body
    );
    let home = probe(&state, "/").await.unwrap();
    assert!(!home.body.contains("/local/templates/landing/"));

    // Repeated import: the rule already exists, the file does not change.
    import(&dir, vec![page, audit()]).await;
    let again = std::fs::read_to_string(dir.join("bystrex.toml")).unwrap();
    assert_eq!(again, text);
    let migration = std::fs::read_to_string(dir.join("MIGRATION.md")).unwrap();
    assert!(
        migration.contains("— the rule already exists"),
        "{migration}"
    );
}

/// A broken `bystrex.toml` is not rewritten: conditions become items for a human.
#[tokio::test(flavor = "multi_thread")]
async fn broken_config_is_left_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("site");
    init::bare(&dir, "https://site.test", "Site").unwrap();
    copy_dir(
        &dir.join("local/templates/main"),
        &dir.join("local/templates/landing"),
    );
    let path = dir.join("bystrex.toml");
    let mut text = std::fs::read_to_string(&path).unwrap();
    import(&dir, vec![]).await;
    text.push_str("\n[site.oops\n");
    std::fs::write(&path, &text).unwrap();
    let file = dir.with_extension("export.json");
    let mut doc = fixture();
    doc["records"] = json!([audit()]);
    std::fs::write(&file, doc.to_string()).unwrap();
    let _ = commands::import(&dir, &file, false).await;
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    // The same result directly: nothing added, understood conditions come with a ready rule.
    let audit: bystrex_core::migrate_audit::AuditRecord = serde_json::from_value(audit()).unwrap();
    let assigned = bystrex_core::migrate_assign::apply(&dir, &audit.assignments).unwrap();
    assert!(assigned
        .iter()
        .all(|a| a.status != bystrex_core::migrate_assign::Status::Added));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
}
