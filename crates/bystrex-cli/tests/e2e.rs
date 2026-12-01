#![allow(clippy::unwrap_used, clippy::expect_used)]
//! End-to-end scenario: init → check → import a fixture → the site responds.

use std::path::{Path, PathBuf};
use std::process::Command;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use bystrex_web::{router, Mode};
use tower::ServiceExt;

fn bystrex(dir: &Path, args: &[&str]) -> (bool, String) {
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
    (output.status.success(), text)
}

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/migrate.json")
}

async fn status(root: &Path, uri: &str) -> StatusCode {
    fetch(root, uri).await.0
}

/// Status, Content-Type and body of a site response.
async fn fetch(root: &Path, uri: &str) -> (StatusCode, String, String) {
    let state = bystrex_cli::commands::app_state(root, Mode::Serve)
        .await
        .unwrap();
    let request = Request::get(uri).body(Body::empty()).unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    state.db().close().await;
    (
        status,
        content_type,
        String::from_utf8_lossy(&body).into_owned(),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn init_check_import_serve() {
    let tmp = tempfile::tempdir().unwrap();
    let site = tmp.path().join("site");

    let (ok, out) = bystrex(tmp.path(), &["init", "site"]);
    assert!(ok, "{out}");
    assert!(site.join("bystrex.toml").is_file());
    // A hint for an AI agent.
    let agents = std::fs::read_to_string(site.join("AGENTS.md")).unwrap();
    assert!(agents.contains("bystrex check"), "{agents}");
    assert!(site.join("data/bystrex.db").is_file());
    assert!(!site.join("data/seed.json").exists());

    // A fresh site passes the check and responds.
    let (ok, out) = bystrex(&site, &["check"]);
    assert!(ok, "{out}");
    assert_eq!(status(&site, "/").await, StatusCode::OK);
    assert_eq!(
        status(&site, "/news/project/site-launched/").await,
        StatusCode::OK
    );

    // The tab icon is an SVG from the template folder, linked in the layout.
    let (code, _, page) = fetch(&site, "/").await;
    assert_eq!(code, StatusCode::OK);
    assert!(
        page.contains(r#"href="/local/templates/main/favicon.svg""#),
        "{page}"
    );
    let (code, content_type, icon) = fetch(&site, "/local/templates/main/favicon.svg").await;
    assert_eq!(code, StatusCode::OK);
    assert!(content_type.starts_with("image/svg+xml"), "{content_type}");
    assert!(icon.contains("<svg") && !icon.contains("<script"), "{icon}");

    // A repeated init into an occupied directory refuses and breaks nothing.
    let (ok, out) = bystrex(tmp.path(), &["init", "site"]);
    assert!(!ok);
    assert!(out.contains("not empty"), "{out}");

    // Fixture import: the "Services" schema appears in schema/*.auto.toml.
    let fixture = fixture();
    let (ok, out) = bystrex(&site, &["import", fixture.to_str().unwrap()]);
    // Demo news already took the infoblock with ID 1: the previous ID 3 is not applied
    // to a filled infoblock; that is an error in the report, but records are migrated.
    assert!(!ok, "{out}");
    assert!(
        out.contains("Errors in records: 1") && out.contains("old ID 3 cannot be applied"),
        "{out}"
    );
    assert!(out.contains("media: created 1"), "{out}");
    assert!(out.contains("Search index:"), "{out}");
    assert!(site.join("schema/services.auto.toml").is_file());
    assert!(site.join("pages/contacts.html").is_file());
    // The hand-written schema/news.toml is untouched; the auto file does not duplicate its properties.
    let auto = std::fs::read_to_string(site.join("schema/news.auto.toml")).unwrap();
    assert!(!auto.contains("[iblock]"), "{auto}");

    // The new infoblock has no templates: check catches that and returns exit code 1.
    let (ok, out) = bystrex(&site, &["check", "--json"]);
    assert!(!ok);
    let report: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(report["ok"], false);
    let codes: Vec<&str> = report["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"BX502"), "{out}");

    // A previous address with Cyrillic opens.
    let legacy = "/%D0%BD%D0%BE%D0%B2%D0%BE%D1%81%D1%82%D0%B8/%D0%BA%D0%BE%D0%BC%D0%BF%D0%B0%D0%BD%D0%B8%D1%8F/";
    assert_eq!(status(&site, legacy).await, StatusCode::OK);
    assert_eq!(
        status(&site, "/company.html").await,
        StatusCode::MOVED_PERMANENTLY
    );

    // Smart filter by news tags and search after reindexing.
    let (ok, out) = bystrex(&site, &["reindex"]);
    assert!(ok, "{out}");
    assert!(out.contains("rebuilt"), "{out}");
    assert_eq!(status(&site, "/news/f/tags-ofis/").await, StatusCode::OK);
    assert_eq!(
        status(&site, "/news/f/nope-1/").await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(status(&site, "/search/?q=office").await, StatusCode::OK);

    // The database backup goes to data/backup.
    let (ok, out) = bystrex(&site, &["backup"]);
    assert!(ok, "{out}");
    assert!(out.contains("Database backup"), "{out}");
    let copies: Vec<_> = std::fs::read_dir(site.join("data/backup"))
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "db"))
        .collect();
    assert_eq!(copies.len(), 1);

    // A repeated import is idempotent.
    // The "News" infoblock ID mismatch stays the same and is reported again.
    let (ok, out) = bystrex(&site, &["import", fixture.to_str().unwrap(), "--json"]);
    assert!(!ok, "{out}");
    let report: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(report["error_count"], 1);
    assert_eq!(report["counts"]["element"]["created"], 0);
    assert_eq!(report["counts"]["element"]["updated"], 6);
}

#[test]
fn commands_outside_project_explain_what_to_do() {
    let tmp = tempfile::tempdir().unwrap();
    let (ok, out) = bystrex(tmp.path(), &["serve"]);
    assert!(!ok);
    assert!(out.contains("bystrex init"), "{out}");
    let (ok, out) = bystrex(tmp.path(), &["check"]);
    assert!(!ok);
    assert!(out.contains("BX101"), "{out}");
}

#[tokio::test(flavor = "multi_thread")]
async fn schema_plan_apply_and_mcp() {
    let tmp = tempfile::tempdir().unwrap();
    let site = tmp.path().join("site");
    let (ok, out) = bystrex(tmp.path(), &["init", "site"]);
    assert!(ok, "{out}");
    assert!(site.join("local/php_interface/bystrex.d.ts").is_file());
    let agents = std::fs::read_to_string(site.join("AGENTS.md")).unwrap();
    assert!(agents.contains("### News — `news`"), "{agents}");

    let (ok, out) = bystrex(&site, &["schema", "plan"]);
    assert!(ok && out.contains("matches"), "{out}");

    // The news source became a number: text values would be lost.
    let file = site.join("schema/news.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    let edited = text.replacen("type = \"string\"", "type = \"number\"", 1);
    std::fs::write(&file, edited).unwrap();

    let (ok, out) = bystrex(&site, &["schema", "plan"]);
    assert!(ok, "{out}");
    assert!(out.contains("~ news.SOURCE — changed: type"), "{out}");
    assert!(out.contains("[--allow-destructive required]"), "{out}");

    let (ok, out) = bystrex(&site, &["check", "--json"]);
    assert!(ok, "{out}");
    assert!(out.contains("\"BX602\""), "{out}");

    let (ok, out) = bystrex(&site, &["schema", "apply"]);
    assert!(!ok && out.contains("not applied"), "{out}");
    let (ok, out) = bystrex(&site, &["schema", "apply", "--allow-destructive"]);
    assert!(ok && out.contains("Schema applied"), "{out}");
    let (ok, out) = bystrex(&site, &["schema", "plan"]);
    assert!(ok && out.contains("matches"), "{out}");

    // MCP over stdio: the agent gets the schema.
    let mut child = Command::new(env!("CARGO_BIN_EXE_bystrex"))
        .arg("mcp")
        .current_dir(&site)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{}}}}"#
        )
        .unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"get_schema","arguments":{{"iblock":"news"}}}}}}"#).unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let lines: Vec<serde_json::Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(
        lines[1]["result"]["structuredContent"]["properties"][0]["type"],
        "number"
    );
}
