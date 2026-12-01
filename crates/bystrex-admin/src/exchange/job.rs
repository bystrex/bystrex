//! The `import` step: unpacking the archive and importing the file in the background.
//!
//! 1C waits for a response to each request, while a large file takes minutes to import.
//! The import runs as a separate task; the request waits for it up to [`WAIT`] and answers
//! `progress` with the number of processed records until the task finishes.
//! After a server restart the task is gone: the next `import` of the same file
//! starts it over; the import by `xml_id` is repeatable without duplicates.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bystrex_1c::convert::{Converter, Records, State};
use bystrex_1c::exchange::{is_xml, text, unzip, Reply, UnzipLimits};
use bystrex_1c::Parser;
use bystrex_core::events::EventCtx;
use bystrex_core::exchange_1c::Missing;
use bystrex_core::CoreError;
use bystrex_db::catalog::exchange as store;
use bystrex_db::import::Options;
use bystrex_web::AppState;
use serde_json::json;
use tokio::sync::Notify;

use super::files;
use crate::error::AdminError;
use crate::Admin;

/// How long the request waits for the task before answering `progress`.
const WAIT: Duration = Duration::from_secs(20);

#[derive(Default)]
struct Job {
    records: AtomicU64,
    result: Mutex<Option<Result<(), String>>>,
    done: Notify,
}

/// Running imports by session and file.
#[derive(Default)]
pub(crate) struct Jobs(Mutex<HashMap<String, Arc<Job>>>);

impl Jobs {
    fn get_or_start(&self, key: &str, start: impl FnOnce(Arc<Job>)) -> Arc<Job> {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(job) = map.get(key) {
            return job.clone();
        }
        let job = Arc::new(Job::default());
        map.insert(key.to_owned(), job.clone());
        start(job.clone());
        job
    }

    fn remove(&self, key: &str) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(key);
    }
}

pub(super) async fn import(
    admin: &Admin,
    session: &str,
    archive: Option<&str>,
    dir: &Path,
    name: &str,
) -> Result<Reply, AdminError> {
    let db = admin.app.db();
    if let Some(archive) = archive {
        let (zip, dest) = (dir.join(archive), dir.to_path_buf());
        let unpacked =
            tokio::task::spawn_blocking(move || unzip(&zip, &dest, UnzipLimits::default()))
                .await
                .map_err(|e| AdminError::Internal(e.to_string()))?;
        store::set_archive(db, session, None).await?;
        return Ok(match unpacked {
            Ok(_) => Reply::progress(text::UNZIP_DONE),
            Err(e) => {
                tracing::warn!(error = %e, "1C exchange: archive rejected");
                Reply::failure(text::UNZIP_FAILED)
            }
        });
    }
    let path = dir.join(name);
    if !is_xml(name) || !path.is_file() {
        return Ok(Reply::failure(text::OPEN_FAILED));
    }
    let key = format!("{session}:{name}");
    let app = admin.app.clone();
    let file = name.to_owned();
    let job = admin.jobs.get_or_start(&key, |job| {
        tokio::spawn(async move {
            let result = run(&app, &path, &file, &job).await;
            *job.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
            job.done.notify_waiters();
        });
    });
    let finished = |job: &Job| job.result.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if finished(&job).is_none() {
        let wait = job.done.notified();
        if finished(&job).is_none() {
            let _ = tokio::time::timeout(WAIT, wait).await;
        }
    }
    Ok(match finished(&job) {
        None => Reply::progress(format!(
            "Processed {} file records.",
            job.records.load(Ordering::Relaxed)
        )),
        Some(result) => {
            admin.jobs.remove(&key);
            match result {
                Ok(()) => Reply::success(text::IMPORT_DONE),
                Err(e) => Reply::failure(e),
            }
        }
    })
}

/// Codes of site infoblocks that do not belong to 1C catalogs.
async fn foreign_codes(app: &AppState, state: &State) -> Result<Vec<String>, AdminError> {
    let ours: Vec<String> = state
        .catalogs
        .values()
        .flat_map(|c| [c.code.clone(), c.offers_code()])
        .collect();
    Ok(bystrex_db::iblocks::list(app.db())
        .await?
        .into_iter()
        .map(|i| i.code)
        .filter(|c| !ours.contains(c))
        .collect())
}

async fn load_state(app: &AppState) -> Result<State, AdminError> {
    Ok(match store::load_state(app.db()).await? {
        Some(json) => {
            serde_json::from_str(&json).map_err(|e| AdminError::Internal(e.to_string()))?
        }
        None => State::default(),
    })
}

/// The first database second after the current one. `updated_at` is stored with
/// one-second precision: otherwise a product written by the previous import in the same second
/// would look updated now and would not be deactivated.
async fn next_second(db: &bystrex_db::Db) -> Result<String, bystrex_db::DbError> {
    let start = store::now(db).await?;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let now = store::now(db).await?;
        if now > start {
            return Ok(now);
        }
    }
    store::now(db).await
}

async fn run(app: &AppState, path: &PathBuf, name: &str, job: &Job) -> Result<(), String> {
    let internal = |e: &dyn std::fmt::Display| {
        tracing::error!(error = %e, file = name, "1C exchange: import");
        format!("Error importing file {name}.")
    };
    // A handler may reject the file: 1C shows its text in the exchange log.
    let before = app
        .bus()
        .emit_sync("before:1c.import", EventCtx::new(json!({ "file": name })))
        .await;
    if let Some(reason) = before.cancelled {
        return Err(reason);
    }
    let state = load_state(app).await.map_err(|e| internal(&e))?;
    let mut conv = Converter::new(state.clone());
    conv.reserve(foreign_codes(app, &state).await.map_err(|e| internal(&e))?);
    let db = app.db();
    let full = name.eq_ignore_ascii_case("import.xml");
    let since = if full {
        next_second(db).await
    } else {
        store::now(db).await
    };
    let since = since.map_err(|e| internal(&e))?;
    let file = std::fs::File::open(path).map_err(|_| text::OPEN_FAILED.to_owned())?;
    let parser = Parser::new(file).map_err(|e| format!("{}: {e}", text::OPEN_FAILED))?;
    // A parse error cuts the file short: the import from it is incomplete, and deactivation
    // based on an incomplete file would turn off the whole catalog.
    // `true` means a refusal whose text 1C receives as is.
    let broken: Mutex<Option<(bool, String)>> = Mutex::new(None);
    let mut spool = files::Spool::new(app.root()).map_err(|e| internal(&e))?;
    let records = Records::new(parser, &mut conv)
        .on_files(|f| spool.push(&f))
        .map(|r| {
            job.records.fetch_add(1, Ordering::Relaxed);
            r.map_err(|e| {
                let message = e.to_string();
                let fatal = matches!(e, bystrex_1c::Error::Fatal(_));
                *broken.lock().unwrap_or_else(|p| p.into_inner()) = Some((fatal, message.clone()));
                CoreError::Migrate(message)
            })
        });
    let options = Options {
        catalog: true,
        exchange_codes: true,
    };
    let (report, _) = bystrex_db::project_import::import_records(db, app.root(), records, options)
        .await
        .map_err(|e| match e {
            // An XML parse error is a response to 1C with the reason: it shows in the exchange log.
            bystrex_db::DbError::Core(CoreError::Migrate(m)) => {
                format!("Metadata import error. {m}")
            }
            other => internal(&other),
        })?;
    if let Some((fatal, message)) = broken.into_inner().unwrap_or_else(|p| p.into_inner()) {
        tracing::warn!(file = name, "1C exchange: file not parsed: {message}");
        return Err(if fatal {
            message
        } else {
            format!("Metadata import error. {message}")
        });
    }
    for error in report.errors.iter().take(20) {
        tracing::warn!(file = name, "1C exchange: {error}");
    }
    for warning in conv.warnings.iter().take(20) {
        tracing::warn!(file = name, "1C exchange: {warning}");
    }
    let dir = super::exchange_dir(app.root());
    let with_files = files::attach(app, &dir, &mut spool)
        .await
        .map_err(|e| internal(&e))?;
    if with_files > 0 {
        tracing::info!(
            file = name,
            "1C exchange: files linked to {with_files} products"
        );
    }
    // A full 2.x export (`import.xml`) deactivates what is missing from it,
    // if so configured. A 3.1 package is split into parts and sends
    // `mode=deactivate` for this.
    if full {
        let settings = app.site().await.project.config.exchange_1c.clone();
        for code in &conv.full_catalogs {
            if settings.missing_elements == Missing::Deactivate {
                store::deactivate_elements(db, std::slice::from_ref(code), &since)
                    .await
                    .map_err(|e| internal(&e))?;
            }
            if settings.missing_sections == Missing::Deactivate {
                store::deactivate_sections(db, code, &conv.groups)
                    .await
                    .map_err(|e| internal(&e))?;
            }
        }
    }
    // Records bypassed `save_element`: search and the smart filter learn about them
    // from a full index rebuild. Its failure does not cancel the import.
    reindex(app, name).await;
    let state = serde_json::to_string(conv.state()).map_err(|e| internal(&e))?;
    store::save_state(db, &state)
        .await
        .map_err(|e| internal(&e))?;
    let counts = serde_json::to_value(&report.counts).unwrap_or_default();
    if let Err(e) = app
        .emit_after(
            "after:1c.import",
            &json!({ "file": name, "counts": counts }),
        )
        .await
    {
        tracing::warn!(error = %e, "1C exchange: after:1c.import event");
    }
    Ok(())
}

/// `mode=deactivate&timestamp=…`: deactivates elements and sections in 1C catalogs
/// not updated since the exchange started.
/// Products and groups are turned off by their own settings; with `"none"` the response is also
/// success: 1C must not consider the exchange failed.
pub(super) async fn deactivate(admin: &Admin, timestamp: i64) -> Result<Reply, AdminError> {
    let settings = admin.app.site().await.project.config.exchange_1c.clone();
    let db = admin.app.db();
    let state = load_state(&admin.app).await?;
    let codes: Vec<String> = state
        .catalogs
        .values()
        .flat_map(|c| [c.code.clone(), c.offers_code()])
        .collect();
    let since = store::unix_to_db(db, timestamp).await?;
    let mut changed = 0;
    if settings.missing_elements == Missing::Deactivate {
        changed += store::deactivate_elements(db, &codes, &since).await?;
    }
    if settings.missing_sections == Missing::Deactivate {
        changed += store::deactivate_stale_sections(db, &codes, &since).await?;
    }
    if changed > 0 {
        reindex(&admin.app, "deactivate").await;
    }
    Ok(Reply::success(text::DEACTIVATE_DONE))
}

async fn reindex(app: &AppState, file: &str) {
    match app.reindex().await {
        Ok(count) => tracing::info!(file, count, "1C exchange: search index rebuilt"),
        Err(error) => {
            tracing::warn!(file, %error, "1C exchange: index not rebuilt; run bystrex reindex")
        }
    }
}
