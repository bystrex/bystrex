//! `bystrex migrate sync [dir] [--finish]`: carries over changes made
//! on the previous site after the full migration (`step=changes`). The log cursor is saved only after
//! a successful import: if interrupted, a rerun fetches the same changes
//! again, and the import is idempotent. `--finish` is the final sync before
//! switching the domain: after it the exporter revokes the token and the log.

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{bail, Context};

use crate::migrate_fetch::{Exporter, JournalLost};
use crate::migrate_files::fetch_media;
use crate::migrate_run::{checked_lines, load_state, save_state, work_dir};

pub async fn run(dir: &Path, token: &str, finish: bool) -> anyhow::Result<ExitCode> {
    let work = work_dir(dir);
    let state_path = work.join("state.json");
    let mut state = match load_state(&state_path)? {
        Some(state) if state.records_done && !work.join("records.ndjson").exists() => state,
        _ => bail!(
            "{} has no completed migration: first run bystrex migrate https://old.example",
            dir.display()
        ),
    };
    let Some(mut cursor) = state.journal else {
        bail!("the old site's exporter does not keep a change log: migrate the site again with bystrex migrate");
    };
    let exporter = Exporter::new(&state.endpoint, token)?;
    let origin = exporter.origin().as_str().trim_end_matches('/').to_owned();

    println!("Changes from {origin} after log record {cursor}");
    let changes = work.join("changes.ndjson");
    let mut file = std::fs::File::create(&changes)?;
    writeln!(
        file,
        "{}",
        serde_json::json!({"kind": "manifest", "format": 1, "source": origin})
    )?;
    let mut total = 0usize;
    loop {
        let chunk = match exporter.changes(cursor).await {
            Ok(chunk) => chunk,
            Err(error) if error.downcast_ref::<JournalLost>().is_some() => {
                drop(file);
                std::fs::remove_file(&changes).ok();
                // Nothing left to sync from: the next run is a full migration.
                std::fs::remove_file(&state_path).ok();
                bail!(
                    "{error}: some changes may have missed the log. Issue a new token on the \"Bystrex migration\" page and migrate the site again: bystrex migrate {origin} <new directory>. Moving over this project will not delete what was deleted on the old site"
                );
            }
            Err(error) => return Err(error),
        };
        for line in checked_lines(&chunk.body)? {
            writeln!(file, "{line}")?;
            total += 1;
        }
        cursor = chunk.cursor;
        if !chunk.more {
            break;
        }
    }
    file.sync_data()?;
    drop(file);
    println!("  records received: {total}");

    let mut ok = true;
    if total > 0 {
        let problems = fetch_media(&exporter, dir, &changes).await?;
        for problem in &problems {
            eprintln!("  {problem}");
        }
        let imported = crate::commands::import(dir, &changes, false)
            .await
            .context("changes not imported")?;
        println!();
        let verified = crate::migrate::verify(
            dir,
            crate::migrate::Sources {
                sitemap: None,
                old: None,
                export: None,
            },
            false,
        )
        .await?;
        ok = problems.is_empty() && imported == ExitCode::SUCCESS && verified == ExitCode::SUCCESS;
    }
    // The changes file holds site records: after import there is no reason to keep it on disk.
    std::fs::remove_file(&changes).ok();
    if !ok {
        println!("There are errors (see above). Fix them and run the sync again: it picks up the same changes.");
        return Ok(ExitCode::FAILURE);
    }
    state.journal = Some(cursor);
    save_state(&state_path, &state)?;
    if finish {
        exporter.done().await.context(
            "the exporter did not confirm completion; revoke the token in the old site's admin",
        )?;
        std::fs::remove_file(&state_path).ok();
        println!("The migration is complete: the token is revoked, the log is stopped. Next: switch the address to the new site and delete the bystrex.migrate module.");
    } else {
        println!("Changes synced. Next sync: bystrex migrate sync; the last one with --finish.");
    }
    Ok(ExitCode::SUCCESS)
}
