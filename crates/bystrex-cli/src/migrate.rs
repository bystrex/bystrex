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

/// What the new site is compared with besides its own records.
pub struct Sources<'a> {
    pub sitemap: Option<&'a Path>,
    pub old: Option<&'a str>,
    pub export: Option<&'a Path>,
}

pub async fn verify(root: &Path, sources: Sources<'_>, json: bool) -> anyhow::Result<ExitCode> {
    let Sources {
        sitemap,
        old,
        export,
    } = sources;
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
    if let Some(file) = export {
        let reader = bystrex_core::migrate::Reader::open(file)
            .with_context(|| format!("reading {}", file.display()))?;
        report.prices = Some(bystrex_db::catalog::verify_prices::check(state.db(), reader).await?);
    }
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
        if let Some(p) = &report.prices {
            for d in &p.diffs {
                println!(
                    "PRICE {}/{} {} from {}: {}, expected {}",
                    d.iblock,
                    d.xml_id,
                    d.price_type,
                    d.quantity_from,
                    d.actual.as_deref().unwrap_or("missing"),
                    d.expected
                );
            }
            println!("Prices: checked {}, differing {}", p.checked, p.differing);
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
