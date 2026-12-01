//! The previous site's site template: `…/templates/<template>/` with
//! `header.php` and `footer.php` → `local/templates/<template>/` with `layout.html`.
//!
//! Untouched `bystrex init` skeleton files are replaced, edited ones stay.
//! Templates the previous template did not have (page, 404, search, core
//! blocks) are taken from the main site template so pages open right away.

use std::path::{Path, PathBuf};

use bystrex_core::layout::{self, TEMPLATES};
use bystrex_core::sites::check::is_template_name;
use bystrex_core::Project;

use crate::migrate_template::append_migration;

/// Walk depth of the main template when copying missing templates.
const MAX_DEPTH: usize = 8;

/// Migrates the site template `name` from the folder `source` into the project `root`.
/// Returns a line for output and the report, if there was a migration.
pub fn convert(
    root: &Path,
    source: &Path,
    name: &str,
) -> (String, Option<bystrex_migrate::Report>) {
    let shown = source
        .strip_prefix(root)
        .unwrap_or(source)
        .display()
        .to_string();
    if name == layout::DEFAULT_COMPONENT_TEMPLATE {
        let line = format!(
            "{shown}: {name} holds shared component templates, the header and footer are not migrated — \
             port them by hand if it was a site template"
        );
        return (line, None);
    }
    if !is_template_name(name) {
        return (
            format!("{shown}: invalid template name, port it by hand"),
            None,
        );
    }
    let target_rel = layout::template_dir(name);
    let target = root.join(&target_rel);
    let scaffold_prefix = format!("{target_rel}/");
    let replace = |rel: &Path| {
        let Some(rel) = rel.to_str() else {
            return false;
        };
        crate::init::scaffold(&format!("{scaffold_prefix}{rel}"))
            .is_some_and(|text| std::fs::read(target.join(rel)).is_ok_and(|b| b == text.as_bytes()))
    };
    let mut report = match bystrex_migrate::merge_site_template(source, &target, &replace) {
        Ok(report) => report,
        Err(error) => return (format!("{shown}: not migrated — {error}"), None),
    };
    let base = Project::load(root)
        .map(|p| p.config.site().template().to_owned())
        .unwrap_or_else(|_| "main".to_owned());
    let mut copied = Vec::new();
    if base != name && is_template_name(&base) {
        let from = root.join(layout::template_dir(&base));
        fill(&from, &target, Path::new(""), 0, &mut copied);
    }
    let title = format!("Site template {name}");
    let mut section = report.markdown(&title);
    if !copied.is_empty() {
        section.push_str(&format!(
            "\nNot in the old template — copied from `{TEMPLATES}/{base}/`, \
             style it to the site design:\n\n"
        ));
        for rel in &copied {
            let rel = rel.display().to_string().replace('`', "'");
            section.push_str(&format!("- [ ] `{rel}`\n"));
        }
    }
    if let Err(error) = append_migration(root, &section) {
        return (
            format!("{shown}: MIGRATION.md not updated — {error:#}"),
            Some(report),
        );
    }
    report
        .written
        .extend(copied.iter().map(|rel| target.join(rel)));
    let line = format!(
        "{title} → {target_rel}: MIGRATE places {}, own files kept {}, \
         templates copied {}",
        report.notes.len(),
        report.kept.len(),
        copied.len()
    );
    (line, Some(report))
}

/// An area of the shared templates folder `legacy/local/templates/.default/<folder>/….php`
/// → `local/templates/.default/<folder>/….html`: Bitrix `IncludeFile` looks
/// there if the site template has no such file. An existing file is left alone.
pub fn shared_area(root: &Path, rel: &Path) -> String {
    let shown = rel.display().to_string();
    let prefix = Path::new(bystrex_core::migrate_code::LEGACY)
        .join(TEMPLATES)
        .join(layout::DEFAULT_COMPONENT_TEMPLATE);
    let inner = rel.strip_prefix(&prefix).ok().and_then(Path::to_str);
    let Some(file) = inner.and_then(bystrex_core::areas::rel) else {
        return format!("{shown}: invalid file name, the area is not migrated");
    };
    let target_rel = format!(
        "{}/{file}",
        layout::template_dir(layout::DEFAULT_COMPONENT_TEMPLATE)
    );
    let target = root.join(&target_rel);
    if std::fs::symlink_metadata(&target).is_ok() {
        return format!("{shown}: {target_rel} already exists, left as is");
    }
    let src = match std::fs::read_to_string(root.join(rel)) {
        Ok(src) => src,
        Err(error) => return format!("{shown}: not read — {error}"),
    };
    let done = match bystrex_migrate::page(&src) {
        Ok(done) => done,
        Err(error) => return format!("{shown}: not migrated — {}", error.message),
    };
    let written = target
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&target, done.jinja.as_bytes()));
    if let Err(error) = written {
        return format!("{shown}: not written — {error}");
    }
    let report = bystrex_migrate::Report {
        written: vec![target],
        notes: done.notes.into_iter().map(|n| (shown.clone(), n)).collect(),
        kept: Vec::new(),
    };
    let title = format!("Area {target_rel}");
    if let Err(error) = append_migration(root, &report.markdown(&title)) {
        return format!("{shown}: MIGRATION.md not updated — {error:#}");
    }
    format!("{title}: MIGRATE places {}", report.notes.len())
}

/// Copies `*.html` templates missing in `to` from `from`; the migrated template's
/// `layout.html` is left alone. File system links are not followed.
fn fill(from: &Path, to: &Path, rel: &Path, depth: usize, copied: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(from.join(rel)) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let child = rel.join(entry.file_name());
        if kind.is_dir() {
            fill(from, to, &child, depth + 1, copied);
            continue;
        }
        let html = child.extension().is_some_and(|e| e == "html");
        if !kind.is_file() || !html || child == Path::new("layout.html") {
            continue;
        }
        let dst = to.join(&child);
        if std::fs::symlink_metadata(&dst).is_ok() {
            continue;
        }
        let done = dst
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::copy(entry.path(), &dst));
        if done.is_ok() {
            copied.push(child);
        }
    }
}

/// `bystrex migrate template <site template folder>`: into the project `dir` or the folder `to`.
/// Exit code 1 means MIGRATE places are left.
pub fn run_dir(
    dir: &Path,
    source: &Path,
    to: Option<PathBuf>,
    force: bool,
) -> anyhow::Result<std::process::ExitCode> {
    use anyhow::Context;
    let report = match to {
        Some(to) => {
            let report = bystrex_migrate::convert_site_template(source, &to, force)?;
            println!("Site template → {}", to.display());
            report
        }
        None => {
            anyhow::ensure!(
                dir.join("bystrex.toml").is_file(),
                "site not found: run in the site folder or pass --dir or --to"
            );
            let name = source
                .file_name()
                .and_then(|n| n.to_str())
                .context("could not get the template name from the path")?;
            let (line, report) = convert(dir, source, name);
            println!("{line}");
            report.context("the site template is not migrated")?
        }
    };
    for (file, note) in &report.notes {
        println!("  MIGRATE {file}:{} — {}", note.line, note.text);
    }
    for path in &report.kept {
        println!("  kept own {}", path.display());
    }
    Ok(if report.notes.is_empty() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::from(1)
    })
}
