//! `bystrex migrate <address> --token …`: migration in one
//! command. Creates a project without demo data, fetches records in batches and files,
//! imports, checks the project and the previous addresses. A rerun continues
//! from the last received batch: the import is idempotent by `xml_id`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{bail, ensure, Context};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::migrate_fetch::Exporter;
use crate::migrate_files::fetch_media;

/// Where the command keeps the export before import: `data/migrate/`.
pub(crate) fn work_dir(dir: &Path) -> PathBuf {
    dir.join("data").join("migrate")
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct State {
    /// Exporter address: only the same migration can be resumed.
    pub endpoint: String,
    /// Number of the next batch of records.
    pub next: u64,
    /// All batches have been received.
    pub records_done: bool,
    /// Change log number from which `bystrex migrate sync` asks for
    /// changes. Taken from the manifest before the first batch: whatever changed
    /// during the export arrives with the sync.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub journal: Option<u64>,
}

pub(crate) fn load_state(path: &Path) -> anyhow::Result<Option<State>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(
            serde_json::from_slice(&bytes).context("data/migrate/state.json is corrupted")?,
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub(crate) fn save_state(path: &Path, state: &State) -> anyhow::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(state)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Batch lines: each is an object with `kind`; a manifest inside a batch is not allowed.
pub(crate) fn checked_lines(chunk: &[u8]) -> anyhow::Result<Vec<&str>> {
    let text = std::str::from_utf8(chunk).context("the record batch is not UTF-8")?;
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let record: Json = serde_json::from_str(line)
            .with_context(|| format!("batch line {} is not JSON", i + 1))?;
        let kind = record.get("kind").and_then(Json::as_str);
        ensure!(
            kind.is_some_and(|k| k != "manifest"),
            "batch line {}: no kind field or a repeated manifest",
            i + 1
        );
        out.push(line);
    }
    Ok(out)
}

async fn fetch_records(
    exporter: &Exporter,
    dir: &Path,
    manifest: &Json,
) -> anyhow::Result<PathBuf> {
    let work = work_dir(dir);
    std::fs::create_dir_all(&work)?;
    let (state_path, records) = (work.join("state.json"), work.join("records.ndjson"));
    let endpoint = exporter.endpoint().to_string();
    let mut state = match load_state(&state_path)? {
        Some(state) if state.endpoint != endpoint => bail!(
            "a migration from another address ({}) was started in {}; delete data/migrate/ to start over",
            dir.display(),
            state.endpoint
        ),
        // An export without a records file has already been imported: a new run is a new migration.
        Some(state) if records.exists() => state,
        _ => State {
            endpoint,
            journal: manifest.get("journal").and_then(Json::as_u64),
            ..State::default()
        },
    };
    if state.records_done && records.exists() {
        return Ok(records);
    }
    if state.next == 0 {
        let mut head = manifest.clone();
        if let Some(map) = head.as_object_mut() {
            map.insert("kind".into(), "manifest".into());
        }
        std::fs::write(&records, format!("{head}\n"))?;
    }
    let mut total = 0usize;
    loop {
        let (chunk, next) = exporter.records(state.next).await?;
        let lines = checked_lines(&chunk)?;
        total += lines.len();
        let mut file = std::fs::OpenOptions::new().append(true).open(&records)?;
        for line in lines {
            writeln!(file, "{line}")?;
        }
        file.sync_data()?;
        match next {
            Some(next) => state.next = next,
            None => state.records_done = true,
        }
        save_state(&state_path, &state)?;
        println!("  records received in this run: {total}");
        if state.records_done {
            return Ok(records);
        }
    }
}

/// What `download` received: the records file, the files folder and notes on files.
pub struct Downloaded {
    pub records: PathBuf,
    pub upload: PathBuf,
    pub problems: Vec<String>,
}

/// Only fetching the export, without a project or import: records go to
/// `<dir>/data/migrate/records.ndjson`, files to `<dir>/data/upload/`.
/// A rerun continues from the last batch. The token is not revoked:
/// the export can be fetched again.
pub async fn download(url: &str, token: &str, dir: &Path) -> anyhow::Result<Downloaded> {
    let exporter = Exporter::new(url, token)?;
    let manifest = exporter.manifest().await?;
    println!("Records from {}", exporter.origin());
    let records = fetch_records(&exporter, dir, &manifest).await?;
    let problems = fetch_media(&exporter, dir, &records).await?;
    Ok(Downloaded {
        records,
        upload: dir.join("data").join("upload"),
        problems,
    })
}

pub async fn run(url: &str, token: &str, dir: &Path) -> anyhow::Result<ExitCode> {
    let exporter = Exporter::new(url, token)?;
    let manifest = exporter.manifest().await?;
    let origin = exporter.origin().as_str().trim_end_matches('/').to_owned();
    if !dir.join("bystrex.toml").is_file() {
        let name = exporter.origin().host_str().unwrap_or("Site").to_owned();
        crate::init::bare(dir, &origin, &name)?;
        println!("Project created: {}", dir.display());
    }
    let work = work_dir(dir);
    if let Some(state) = load_state(&work.join("state.json"))? {
        // The migration is already done: a rerun fetches only changes from the log.
        // A full migration would not delete what was deleted on the previous site.
        if state.records_done && state.journal.is_some() && !work.join("records.ndjson").exists() {
            ensure!(
                state.endpoint == exporter.endpoint().as_str(),
                "another site ({}) was migrated into {}",
                dir.display(),
                state.endpoint
            );
            return crate::migrate_sync::run(dir, token, false).await;
        }
    }
    println!("Records from {origin}");
    let records = fetch_records(&exporter, dir, &manifest).await?;
    let problems = fetch_media(&exporter, dir, &records).await?;
    for problem in &problems {
        eprintln!("  {problem}");
    }

    let journal = load_state(&work_dir(dir).join("state.json"))?.and_then(|s| s.journal);
    let imported = crate::commands::import(dir, &records, false).await?;
    let templates = crate::init::iblock_templates(dir)?;
    if !templates.is_empty() {
        println!(
            "Templates for infoblocks without their own: {}",
            templates.join(", ")
        );
    }
    if crate::init::ensure_index(dir)? {
        println!("The export has no home page: a placeholder pages/index.html was written");
    }
    let sitemap = match exporter.sitemap().await {
        Some(xml) => {
            let path = work_dir(dir).join("sitemap.xml");
            std::fs::write(&path, xml)?;
            Some(path)
        }
        None => None,
    };
    println!();
    // Check findings are shown but do not stop the migration.
    let _: ExitCode = crate::commands::check(dir, false).await?;
    println!();
    let verified = crate::migrate::verify(
        dir,
        crate::migrate::Sources {
            sitemap: sitemap.as_deref(),
            old: None,
            export: None,
        },
        false,
    )
    .await?;

    let ok = problems.is_empty() && imported == ExitCode::SUCCESS && verified == ExitCode::SUCCESS;
    if ok {
        // The export holds all site records: after import there is no reason to keep it on disk.
        std::fs::remove_file(&records).ok();
    }
    if ok && journal.is_some() {
        // The previous site keeps a change log: the sync needs the token and the log.
        println!("The migration is ready. While the old site is running, its changes are carried over by");
        println!("  bystrex migrate {origin} {}", dir.display());
        println!(
            "Before switching the address, run bystrex migrate sync --dir {} --finish:",
            dir.display()
        );
        println!("it moves the latest changes and revokes the token.");
    } else if ok {
        if let Err(error) = exporter.done().await {
            eprintln!("The exporter did not confirm completion: {error:#}. Revoke the token and delete the bystrex.migrate module in the old site's admin.");
        }
        println!("The migration is complete. Next: bystrex dev and MIGRATION.md");
    } else {
        println!("There are errors (see above). Fix them and run the command again: it continues where it stopped.");
    }
    Ok(if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_lines_must_be_records() {
        assert_eq!(
            checked_lines(b"{\"kind\":\"iblock\"}\n\n{\"kind\":\"page\"}\r\n")
                .map(|l| l.len())
                .ok(),
            Some(2)
        );
        assert!(checked_lines(b"{\"kind\":\"manifest\",\"format\":1}").is_err());
        assert!(checked_lines(b"[1]").is_err());
        assert!(checked_lines(b"not json").is_err());
    }
}
