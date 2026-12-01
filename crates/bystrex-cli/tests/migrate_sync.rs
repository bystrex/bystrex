#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `bystrex migrate sync` against a fake exporter with a change log:
//! the `step=changes` protocol, data from `fixtures/migrate.json`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use bystrex_cli::{migrate_run, migrate_sync};
use serde_json::{json, Value};

const TOKEN: &str = "t0ken-for-sync";
const PHOTO: &[u8] = b"\xff\xd8\xff\xe0 not a real jpeg";
/// Log number at the time of the full migration.
const START: u64 = 7;
/// Changes per batch: the log spans several batches.
const CHUNK: usize = 2;

#[derive(Clone, Copy, Default, PartialEq)]
enum Fault {
    #[default]
    None,
    /// The log is broken: `409`.
    Lost,
    /// The cursor goes back.
    Backwards,
    /// "There is more", but the cursor did not move.
    Stuck,
}

#[derive(Default)]
struct Exporter {
    manifest: Value,
    records: Vec<Value>,
    journal: Mutex<Vec<(u64, Value)>>,
    fault: Mutex<Fault>,
    done: AtomicBool,
}

#[derive(serde::Deserialize)]
struct Params {
    step: String,
    offset: Option<usize>,
    after: Option<u64>,
}

fn with_headers(body: String, headers: &[(&'static str, String)]) -> Response {
    let mut response = body.into_response();
    for (name, value) in headers {
        response.headers_mut().insert(*name, value.parse().unwrap());
    }
    response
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
            let offset = p.offset.unwrap_or(0).min(ex.records.len());
            let body: String = ex.records[offset..]
                .iter()
                .map(|r| format!("{r}\n"))
                .collect();
            body.into_response()
        }
        ("GET", "media") => PHOTO.into_response(),
        ("GET", "changes") => {
            let after = p.after.unwrap_or(0);
            match *ex.fault.lock().unwrap() {
                Fault::Lost => return StatusCode::CONFLICT.into_response(),
                Fault::Backwards => {
                    return with_headers(String::new(), &[("x-bystrex-cursor", "1".into())])
                }
                Fault::Stuck => {
                    let at = after.to_string();
                    return with_headers(
                        String::new(),
                        &[("x-bystrex-cursor", at.clone()), ("x-bystrex-next", at)],
                    );
                }
                Fault::None => {}
            }
            let journal = ex.journal.lock().unwrap();
            let rest: Vec<_> = journal.iter().filter(|(id, _)| *id > after).collect();
            let chunk = &rest[..rest.len().min(CHUNK)];
            let cursor = chunk.last().map_or(after, |(id, _)| *id);
            let body = chunk.iter().map(|(_, r)| format!("{r}\n")).collect();
            let mut headers = vec![("x-bystrex-cursor", cursor.to_string())];
            if rest.len() > CHUNK {
                headers.push(("x-bystrex-next", cursor.to_string()));
            }
            with_headers(body, &headers)
        }
        ("POST", "done") => {
            ex.done.store(true, Ordering::SeqCst);
            StatusCode::NO_CONTENT.into_response()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn serve() -> (String, Arc<Exporter>) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/migrate.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut manifest = doc["manifest"].clone();
    manifest["journal"] = START.into();
    let exporter = Arc::new(Exporter {
        manifest,
        records: doc["records"].as_array().unwrap().clone(),
        ..Exporter::default()
    });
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

/// A migrated site: a full migration with a log does not finish the migration.
async fn moved(url: &str, ex: &Exporter, dir: &Path) {
    let code = migrate_run::run(url, TOKEN, dir).await.unwrap();
    assert_eq!(code, ExitCode::SUCCESS);
    assert!(
        !ex.done.load(Ordering::SeqCst),
        "the token was revoked before the sync"
    );
    assert_eq!(cursor(dir), Some(START));
}

fn cursor(dir: &Path) -> Option<u64> {
    let text = std::fs::read_to_string(dir.join("data/migrate/state.json")).ok()?;
    serde_json::from_str::<Value>(&text).ok()?["journal"].as_u64()
}

async fn names(dir: &Path, sql: &'static str) -> Vec<String> {
    let (project, _) = bystrex_core::Project::load_lenient(dir);
    let db = bystrex_db::Db::open(&project.db_path()).await.unwrap();
    let rows: Vec<String> = sqlx::query_scalar(sql).fetch_all(db.read()).await.unwrap();
    db.close().await;
    rows
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_and_deletes_follow_the_old_site() {
    let (url, ex) = serve().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("site");
    moved(&url, &ex, &dir).await;

    *ex.journal.lock().unwrap() = vec![
        (
            8,
            json!({"kind": "element", "iblock": "services", "xml_id": "srv-2",
                   "code": "site-migration", "name": "Move in a week", "props": {"DURATION": 7}}),
        ),
        (
            9,
            json!({"kind": "element", "iblock": "services", "id": 300, "xml_id": "srv-3",
                   "code": "support", "name": "Support", "legacy_path": "/услуги/поддержка/"}),
        ),
        (
            10,
            json!({"kind": "delete", "entity": "element", "iblock": "news", "xml_id": "e-4"}),
        ),
        (
            11,
            json!({"kind": "delete", "entity": "element", "iblock": "news", "xml_id": "e-1"}),
        ),
        (
            12,
            json!({"kind": "delete", "entity": "section", "iblock": "news", "xml_id": "s-1"}),
        ),
        // The object is already gone: not an error.
        (
            14,
            json!({"kind": "delete", "entity": "element", "iblock": "news", "xml_id": "gone"}),
        ),
    ];
    let code = migrate_sync::run(&dir, TOKEN, false).await.unwrap();
    assert_eq!(code, ExitCode::SUCCESS);
    assert_eq!(cursor(&dir), Some(14));
    assert!(!ex.done.load(Ordering::SeqCst));
    assert!(!dir.join("data/migrate/changes.ndjson").exists());

    let services = names(
        &dir,
        "SELECT e.name FROM elements e JOIN iblocks i ON i.id = e.iblock_id \
        WHERE i.code = 'services' ORDER BY e.xml_id",
    )
    .await;
    assert_eq!(services, ["Site audit", "Move in a week", "Support"]);
    let news = names(
        &dir,
        "SELECT e.xml_id FROM elements e JOIN iblocks i ON i.id = e.iblock_id \
        WHERE i.code = 'news' ORDER BY e.xml_id",
    )
    .await;
    assert_eq!(news, ["e-2", "e-3"]);
    // The section is deleted with its subsection, and so are the deleted object's previous addresses.
    assert_eq!(
        names(&dir, "SELECT xml_id FROM sections ORDER BY xml_id").await,
        ["s-3"]
    );
    let legacy = names(&dir, "SELECT path FROM legacy_paths ORDER BY path").await;
    assert!(
        legacy
            .iter()
            .all(|p| !p.contains("draft") && !p.contains("company")),
        "{legacy:?}"
    );
    assert!(
        legacy.iter().any(|p| p == "/услуги/поддержка/"),
        "{legacy:?}"
    );

    // A repeat without new changes breaks nothing; --finish revokes the token.
    assert_eq!(
        migrate_sync::run(&dir, TOKEN, false).await.unwrap(),
        ExitCode::SUCCESS
    );
    assert_eq!(cursor(&dir), Some(14));
    assert_eq!(
        migrate_sync::run(&dir, TOKEN, true).await.unwrap(),
        ExitCode::SUCCESS
    );
    assert!(ex.done.load(Ordering::SeqCst));
    assert!(!dir.join("data/migrate/state.json").exists());
}

/// Repeating `bystrex migrate` after a full migration fetches only changes:
/// a full migration would not delete what was deleted on the previous site.
/// Another site is not migrated into the same directory.
#[tokio::test(flavor = "multi_thread")]
async fn rerun_takes_only_changes() {
    let (url, ex) = serve().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("site");
    let early = migrate_sync::run(&dir, TOKEN, false).await.unwrap_err();
    assert!(
        format!("{early:#}").contains("no completed migration"),
        "{early:#}"
    );
    moved(&url, &ex, &dir).await;
    *ex.journal.lock().unwrap() = vec![(
        9,
        json!({"kind": "delete", "entity": "element", "iblock": "news", "xml_id": "e-3"}),
    )];
    let again = migrate_run::run(&url, TOKEN, &dir).await.unwrap();
    assert_eq!(again, ExitCode::SUCCESS);
    assert_eq!(cursor(&dir), Some(9));
    let news = names(
        &dir,
        "SELECT e.xml_id FROM elements e JOIN iblocks i ON i.id = e.iblock_id \
         WHERE i.code = 'news' ORDER BY e.xml_id",
    )
    .await;
    assert!(!news.iter().any(|x| x == "e-3"), "{news:?}");
    assert!(!ex.done.load(Ordering::SeqCst));

    let (other, _) = serve().await;
    let error = migrate_run::run(&other, TOKEN, &dir).await.unwrap_err();
    assert!(format!("{error:#}").contains("another site"), "{error:#}");
    assert_eq!(cursor(&dir), Some(9));
}

/// `step=changes` responses are untrusted input: the cursor does not go back or
/// stand still with "there is more", a foreign token is rejected, and a broken
/// log (`409`) resets the migration, since a change must not be silently lost.
#[tokio::test(flavor = "multi_thread")]
async fn hostile_or_broken_journal_is_refused() {
    let (url, ex) = serve().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("site");
    moved(&url, &ex, &dir).await;

    let wrong = migrate_sync::run(&dir, "wrong", false).await.unwrap_err();
    assert!(format!("{wrong:#}").contains("token"), "{wrong:#}");
    for (fault, text) in [(Fault::Backwards, "back"), (Fault::Stuck, "previous batch")] {
        *ex.fault.lock().unwrap() = fault;
        let error = migrate_sync::run(&dir, TOKEN, false).await.unwrap_err();
        assert!(format!("{error:#}").contains(text), "{error:#}");
        assert_eq!(cursor(&dir), Some(START));
    }

    *ex.fault.lock().unwrap() = Fault::Lost;
    let lost = migrate_sync::run(&dir, TOKEN, false).await.unwrap_err();
    assert!(format!("{lost:#}").contains("log"), "{lost:#}");
    assert!(!dir.join("data/migrate/state.json").exists());
    assert!(!dir.join("data/migrate/changes.ndjson").exists());
    assert!(!ex.done.load(Ordering::SeqCst));
}
