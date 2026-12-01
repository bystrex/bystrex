//! `bystrex migrate verify`: checking previous addresses after migration.

use std::collections::HashSet;
use std::path::Path;
use std::process::ExitCode;

use anyhow::Context;
use bystrex_web::verify::{self, Expect, Source, Target};
use bystrex_web::verify_html::{report_html, sitemap_paths};
use bystrex_web::Mode;

use crate::commands::app_state;

/// No more than this much of `sitemap.xml` is read: protection against a planted huge file.
const MAX_SITEMAP: u64 = 64 * 1024 * 1024;

pub async fn verify(
    root: &Path,
    sitemap: Option<&Path>,
    old: Option<&str>,
    json: bool,
) -> anyhow::Result<ExitCode> {
    let state = app_state(root, Mode::Serve).await?;
    let (mut targets, skipped) = verify::targets(&state).await?;
    if let Some(file) = sitemap {
        let size = std::fs::metadata(file)
            .with_context(|| format!("no file {}", file.display()))?
            .len();
        anyhow::ensure!(
            size <= MAX_SITEMAP,
            "{} is larger than 64 MB",
            file.display()
        );
        let xml =
            std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
        let mut seen: HashSet<String> = targets.iter().map(|t| t.path.clone()).collect();
        for path in sitemap_paths(&xml) {
            if seen.insert(path.clone()) {
                targets.push(Target {
                    path,
                    source: Source::Sitemap,
                    expect: Expect::default(),
                });
            }
        }
    }
    let mut report = verify::verify(&state, targets, skipped).await?;
    let compared = match old {
        Some(old) => Some(crate::migrate_old::compare(&state, old, &mut report).await?),
        None => None,
    };
    let out = root.join("data/migration-report.html");
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&out, report_html(&report))
        .with_context(|| format!("writing {}", out.display()))?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        for check in report
            .checks
            .iter()
            .filter(|c| c.lost || !c.problems.is_empty())
        {
            let verdict = if check.lost { "LOST" } else { "mismatch" };
            println!(
                "{verdict} {} ({} → {}) {}",
                check.path,
                check.status,
                check.final_status,
                check.problems.join("; ")
            );
        }
        if let Some(c) = &compared {
            println!(
                "Compared with the old site: {} pages; did not open there: {}",
                c.pages, c.unavailable
            );
        }
        println!(
            "Checked {}, lost {}, with mismatches {}, inactive skipped {}. Report: {}",
            report.checked,
            report.lost,
            report.mismatched,
            report.skipped,
            out.display()
        );
    }
    Ok(if report.ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}
