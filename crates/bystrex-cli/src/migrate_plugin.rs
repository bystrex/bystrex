//! `bystrex migrate plugin <file.php>`: parsing site PHP without executing it,
//! a draft `local/php_interface/<name>.js` and a `MIGRATION.md` section.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Context;
use bystrex_core::config::ModulesConfig;
use bystrex_core::events::{event_def, Module};
use bystrex_core::Project;
use bystrex_migrate::plugin::{self, MAX_SOURCE};
use bystrex_migrate::plugin_draft;

/// Draft name: `init.php` → `init.js`. Only safe characters.
pub(crate) fn draft_name(file: &Path) -> anyhow::Result<String> {
    let stem = file
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| {
            !s.is_empty()
                && !s.starts_with('.')
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
        })
        .context("file name: only ASCII letters, digits, \"_\", \"-\" and \".\"")?;
    Ok(format!("{stem}.js"))
}

fn module_on(modules: &ModulesConfig, event: &str) -> bool {
    match event_def(event).and_then(|d| d.module) {
        None => true,
        Some(Module::Catalog) => modules.catalog,
        Some(Module::Shop) => modules.shop,
    }
}

/// Result of migrating one file.
pub struct Converted {
    pub analysis: plugin::Analysis,
    pub summary: plugin_draft::Summary,
    pub draft: String,
}

/// Parses `src`, writes the draft to `target` and, if `dir` is a site, appends
/// a `MIGRATION.md` section. `shown` is the source file name for the marks.
pub fn legacy_source(
    dir: &Path,
    modules: &ModulesConfig,
    shown: &str,
    src: &str,
    target: &Path,
) -> anyhow::Result<Converted> {
    let analysis = plugin::analyze(src).with_context(|| shown.to_owned())?;
    let draft = plugin_draft::draft(shown, src, &analysis, &|e| module_on(modules, e));
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("folder {}", parent.display()))?;
    }
    std::fs::write(target, &draft).with_context(|| format!("writing {}", target.display()))?;
    let summary = analysis.summary(&draft);
    if dir.join("bystrex.toml").is_file() {
        let rel = target
            .strip_prefix(dir)
            .unwrap_or(target)
            .display()
            .to_string();
        let section = plugin_draft::markdown(shown, &rel, &analysis, &summary);
        crate::migrate_template::append_migration(dir, &section)?;
    }
    Ok(Converted {
        analysis,
        summary,
        draft,
    })
}

pub fn run(
    dir: &Path,
    file: &Path,
    to: Option<PathBuf>,
    force: bool,
    json: bool,
) -> anyhow::Result<ExitCode> {
    let size = std::fs::metadata(file)
        .with_context(|| format!("no file {}", file.display()))?
        .len();
    if usize::try_from(size).map_or(true, |s| s > MAX_SOURCE) {
        anyhow::bail!(
            "{}: file larger than {} MB",
            file.display(),
            MAX_SOURCE / 1024 / 1024
        );
    }
    let src = std::fs::read_to_string(file)
        .with_context(|| format!("reading {} (UTF-8 encoding required)", file.display()))?;

    let project = Project::load(dir).ok();
    let target = match to {
        Some(to) => to,
        None => {
            let project = project
                .as_ref()
                .context("the site did not load (pass --dir or --to)")?;
            project
                .root
                .join(bystrex_core::layout::PHP_INTERFACE)
                .join(draft_name(file)?)
        }
    };
    if target.exists() && !force {
        anyhow::bail!(
            "{} already exists: --force overwrites it, --to writes elsewhere",
            target.display()
        );
    }
    let modules = project.map(|p| p.config.modules).unwrap_or_default();
    let shown = file.display().to_string();
    let Converted {
        analysis,
        summary,
        draft,
    } = legacy_source(dir, &modules, &shown, &src, &target)?;
    if json {
        let out = serde_json::json!({
            "file": shown,
            "target": target,
            "summary": summary,
            "handlers": analysis.handlers,
            "calls": analysis.calls,
            "blockers": analysis.blockers,
            "includes": analysis.includes,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!("{shown} → {}", target.display());
        println!(
            "  handlers {} (without an equivalent {}), API calls {} (not in the layer {}), \
             places not migrated {}, includes {}",
            summary.handlers,
            summary.handlers_without_event,
            summary.calls,
            summary.calls_missing,
            summary.blockers,
            summary.includes
        );
        for line in draft
            .lines()
            .filter(|l| l.trim_start().starts_with("// MIGRATE:"))
        {
            println!("  {}", line.trim_start().trim_start_matches("// "));
        }
    }
    Ok(if summary.migrate_marks == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}
