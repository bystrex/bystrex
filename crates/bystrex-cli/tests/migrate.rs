#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `bystrex migrate <address> --token …` against a fake exporter on this
//! machine: the exporter protocol, data from `fixtures/migrate.json`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use bystrex_cli::migrate_run;
use serde_json::Value;

const TOKEN: &str = "t0ken-for-test";
const PHOTO: &[u8] = b"\xff\xd8\xff\xe0 not a real jpeg";
/// An image from a text: served by `step=file` only with a signature.
const PLAN: &[u8] = b"\x89PNG plan from the visual editor";
const PLAN_PATH: &str = "medialibrary/9b1/plan.png";
/// Records per batch: the fixture spans several batches.
const CHUNK: usize = 5;

#[derive(Default)]
struct Exporter {
    records: Vec<Value>,
    manifest: Value,
    /// The batch on which the exporter "breaks" with a 500 error (once).
    fail_at: Option<usize>,
    failed: AtomicBool,
    done: AtomicBool,
    media_calls: AtomicUsize,
    /// What to serve on `step=media` instead of the image.
    redirect_media: bool,
}

#[derive(serde::Deserialize)]
struct Params {
    step: String,
    offset: Option<usize>,
    id: Option<i64>,
    path: Option<String>,
    sign: Option<String>,
}

async fn handle(
    State(ex): State<Arc<Exporter>>,
    headers: HeaderMap,
    Query(p): Query<Params>,
    method: axum::http::Method,
) -> Response {
    let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
    if auth != Some(&format!("Bearer {TOKEN}")) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match (method.as_str(), p.step.as_str()) {
        ("GET", "manifest") => ex.manifest.to_string().into_response(),
        ("GET", "records") => {
            let offset = p.offset.unwrap_or(0);
            if ex.fail_at == Some(offset) && !ex.failed.swap(true, Ordering::SeqCst) {
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
            let end = (offset + CHUNK).min(ex.records.len());
            let body: String = ex.records[offset..end]
                .iter()
                .map(|r| format!("{r}\n"))
                .collect();
            let mut response = body.into_response();
            if end < ex.records.len() {
                response
                    .headers_mut()
                    .insert("x-bystrex-next", end.to_string().parse().unwrap());
            }
            response
        }
        ("GET", "media") if p.id == Some(1) => {
            ex.media_calls.fetch_add(1, Ordering::SeqCst);
            if ex.redirect_media {
                return (
                    StatusCode::FOUND,
                    [("location", "http://127.0.0.2:9/steal")],
                )
                    .into_response();
            }
            PHOTO.into_response()
        }
        ("GET", "file")
            if p.path.as_deref() == Some(PLAN_PATH) && p.sign.as_deref() == Some("good") =>
        {
            PLAN.into_response()
        }
        ("POST", "done") => {
            ex.done.store(true, Ordering::SeqCst);
            StatusCode::NO_CONTENT.into_response()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

fn fixture() -> (Value, Vec<Value>) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/migrate.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    (
        doc["manifest"].clone(),
        doc["records"].as_array().unwrap().clone(),
    )
}

async fn serve(exporter: Exporter) -> (String, Arc<Exporter>) {
    let exporter = Arc::new(exporter);
    let app = Router::new()
        .route(
            "/bitrix/tools/bystrex.migrate/export.php",
            get(handle).post(handle),
        )
        .with_state(exporter.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.ok() });
    (format!("http://{addr}"), exporter)
}

fn exporter() -> Exporter {
    let (manifest, mut records) = fixture();
    use sha2::Digest;
    let sha = bystrex_cli::migrate_fetch::hex(&sha2::Sha256::digest(PLAN));
    records.push(
        serde_json::json!({"kind": "file", "path": PLAN_PATH, "sign": "good", "sha256": sha}),
    );
    Exporter {
        manifest,
        records,
        ..Exporter::default()
    }
}

fn read(dir: &Path, rel: &str) -> String {
    std::fs::read_to_string(dir.join(rel)).unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn site_moves_with_one_command_and_resumes() {
    let (url, ex) = serve(Exporter {
        fail_at: Some(CHUNK),
        ..exporter()
    })
    .await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("new-site");

    // The first attempt breaks on the second batch: what arrived is kept.
    let first = migrate_run::run(&url, TOKEN, &dir).await;
    assert!(first.is_err(), "{first:?}");
    let state: Value = serde_json::from_str(&read(&dir, "data/migrate/state.json")).unwrap();
    assert_eq!(state["next"], CHUNK);
    assert!(read(&dir, "bystrex.toml").contains(&format!("base_url = \"{url}\"")));
    // The new project has no sample site demo data.
    assert!(!dir.join("pages/about.md").exists());

    // A repeat continues from the break and finishes the migration.
    let second = migrate_run::run(&url, TOKEN, &dir).await.unwrap();
    assert_eq!(second, ExitCode::SUCCESS);
    assert!(
        ex.done.load(Ordering::SeqCst),
        "the exporter did not get step=done"
    );
    assert_eq!(
        std::fs::read(dir.join("data/upload/iblock/a1/office.jpg")).unwrap(),
        PHOTO
    );
    // An image from a text is at its previous address in data/upload/.
    assert_eq!(
        std::fs::read(dir.join("data/upload").join(PLAN_PATH)).unwrap(),
        PLAN
    );
    // The export is deleted after import; the check report is written.
    assert!(!dir.join("data/migrate/records.ndjson").exists());
    assert!(dir.join("data/migration-report.html").is_file());
    assert!(dir.join("pages/index.html").is_file());
    // The migrated project passes the check.
    let check = bystrex_cli::commands::check(&dir, false).await.unwrap();
    assert_eq!(check, ExitCode::SUCCESS);

    // One more run: everything is in place and the file is not downloaded again.
    let calls = ex.media_calls.load(Ordering::SeqCst);
    std::fs::remove_file(dir.join("data/migrate/state.json")).unwrap();
    let third = migrate_run::run(&url, TOKEN, &dir).await.unwrap();
    assert_eq!(third, ExitCode::SUCCESS);
    assert_eq!(ex.media_calls.load(Ordering::SeqCst), calls);
}

#[tokio::test(flavor = "multi_thread")]
async fn news_without_demo_properties_passes_check() {
    // A real news infoblock rarely has the SOURCE and TAGS properties of the sample site.
    let mut ex = exporter();
    ex.records
        .retain(|r| !(r["kind"] == "property" && r["iblock"] == "news"));
    ex.records.push(serde_json::json!(
        {"kind": "property", "iblock": "news", "code": "AUTHOR", "name": "Author", "type": "string"}
    ));
    for r in ex.records.iter_mut() {
        if r["kind"] == "element" && r["iblock"] == "news" {
            r["props"] = serde_json::json!({"AUTHOR": "Editor"});
        }
    }
    let (url, _) = serve(ex).await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("new-site");
    let done = migrate_run::run(&url, TOKEN, &dir).await.unwrap();
    assert_eq!(done, ExitCode::SUCCESS);
    let element = read(&dir, "local/templates/main/news.element.html");
    assert!(!element.contains("SOURCE"), "{element}");
    let check = bystrex_cli::commands::check(&dir, false).await.unwrap();
    assert_eq!(check, ExitCode::SUCCESS);
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_token_creates_nothing() {
    let (url, _) = serve(exporter()).await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("site");
    let error = migrate_run::run(&url, "wrong", &dir).await.unwrap_err();
    assert!(format!("{error:#}").contains("token"), "{error:#}");
    assert!(!dir.exists());
}

/// `--download-only`: records and files on disk, no project or import, the token
/// is not revoked; an interruption resumes from where it stopped.
#[tokio::test(flavor = "multi_thread")]
async fn download_only_keeps_export_and_token() {
    let (url, ex) = serve(Exporter {
        fail_at: Some(CHUNK),
        ..exporter()
    })
    .await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("export");
    assert!(migrate_run::download(&url, TOKEN, &dir).await.is_err());
    let got = migrate_run::download(&url, TOKEN, &dir).await.unwrap();
    assert!(got.problems.is_empty(), "{:?}", got.problems);
    let lines = read(&dir, "data/migrate/records.ndjson");
    // The manifest and every record exactly once.
    assert_eq!(lines.lines().count(), ex.records.len() + 1);
    assert_eq!(
        std::fs::read(got.upload.join("iblock/a1/office.jpg")).unwrap(),
        PHOTO
    );
    assert!(!dir.join("bystrex.toml").exists());
    assert!(!dir.join("pages").exists());
    assert!(!ex.done.load(Ordering::SeqCst));

    let error = migrate_run::download(&url, "wrong", &tmp.path().join("other")).await;
    assert!(error.is_err());
    assert!(!tmp.path().join("other").exists());
}

/// A file referenced from texts is downloaded only with the exporter signature and only into
/// data/upload/; without a signature, with a foreign signature or an outward path there is a note.
#[tokio::test(flavor = "multi_thread")]
async fn text_files_need_signature() {
    let mut ex = exporter();
    for (path, sign) in [
        ("medialibrary/forged.png", Some("forged")),
        ("../escape.png", Some("good")),
        ("images/unsigned.png", None),
    ] {
        let mut record = serde_json::json!({"kind": "file", "path": path});
        if let Some(sign) = sign {
            record["sign"] = sign.into();
        }
        ex.records.push(record);
    }
    let (url, _) = serve(ex).await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("export");
    let got = migrate_run::download(&url, TOKEN, &dir).await.unwrap();
    assert_eq!(std::fs::read(got.upload.join(PLAN_PATH)).unwrap(), PLAN);
    assert_eq!(got.problems.len(), 3, "{:?}", got.problems);
    assert!(got
        .problems
        .iter()
        .any(|p| p.contains("no exporter signature")));
    assert!(!got.upload.join("medialibrary/forged.png").exists());
    assert!(!dir.join("data/escape.png").exists() && !tmp.path().join("escape.png").exists());
}

/// The export is untrusted input: a file path does not leave data/upload/,
/// redirects are not followed (the token does not go to a foreign address), and a foreign
/// address scheme and plain http to an external host are rejected.
#[tokio::test(flavor = "multi_thread")]
async fn hostile_exporter_is_contained() {
    let mut bad = exporter();
    for record in &mut bad.records {
        if record["kind"] == "media" {
            record["path"] = "/upload/../../../escape.jpg".into();
        }
    }
    bad.records
        .push(serde_json::json!({"kind": "media", "id": 1, "path": "iblock/ok.jpg"}));
    bad.redirect_media = true;
    let (url, ex) = serve(bad).await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("site");
    let code = migrate_run::run(&url, TOKEN, &dir).await.unwrap();
    assert_eq!(code, ExitCode::FAILURE);
    assert!(!tmp.path().join("escape.jpg").exists());
    assert!(!dir.join("escape.jpg").exists());
    assert!(!dir.join("data/upload/iblock/ok.jpg").exists());
    assert_eq!(ex.media_calls.load(Ordering::SeqCst), 1);
    assert!(!ex.done.load(Ordering::SeqCst));

    for url in [
        "http://old.example",
        "file:///etc/passwd",
        "https://u:p@old.example",
    ] {
        let error = migrate_run::run(url, TOKEN, &dir).await.unwrap_err();
        assert!(!format!("{error:#}").is_empty());
    }
}

/// The previous site for `migrate verify --old`: the "About" page has a different
/// title, the news item redirects to a foreign host, everything else is 404.
async fn old_site(uri: axum::http::Uri) -> Response {
    if uri.path() == "/about/index.php" {
        return "<html><head><title>Old title</title></head><body><h1>About the company</h1></body></html>"
            .into_response();
    }
    if uri.query() == Some("ID=102") {
        return (StatusCode::FOUND, [("location", "http://127.0.0.2:9/x")]).into_response();
    }
    StatusCode::NOT_FOUND.into_response()
}

#[tokio::test(flavor = "multi_thread")]
async fn verify_compares_with_old_site_live() {
    let (url, _) = serve(exporter()).await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("site");
    assert_eq!(
        migrate_run::run(&url, TOKEN, &dir).await.unwrap(),
        ExitCode::SUCCESS
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let old = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, Router::new().fallback(old_site))
            .await
            .ok()
    });
    let code = bystrex_cli::migrate::verify(&dir, sources(Some(&old)), false)
        .await
        .unwrap();
    // A title mismatch is not a lost address.
    assert_eq!(code, ExitCode::SUCCESS);
    let report = read(&dir, "data/migration-report.html");
    assert!(
        report.contains("title: on the old site &quot;Old title&quot;"),
        "{report}"
    );
    // The h1 matched, so there is no note about it; the foreign redirect was not followed.
    assert!(!report.contains("h1: on the old site"), "{report}");

    for bad in ["ftp://old.test", "https://u:p@old.test", "not a url"] {
        assert!(
            bystrex_cli::migrate::verify(&dir, sources(Some(bad)), false)
                .await
                .is_err()
        );
    }
}

fn sources(old: Option<&str>) -> bystrex_cli::migrate::Sources<'_> {
    bystrex_cli::migrate::Sources {
        sitemap: None,
        old,
        export: None,
    }
}
