//! A custom component of the previous site on import:
//! `legacy/local/components/<namespace>/<name>/component.php` (or `class.php`)
//! → draft `local/components/<namespace>/<name>/component.js`,
//! `…/templates/<template>/template.php` → a Jinja template next to it.
//!
//! The name is checked the same way as when loading components: the `bx` and
//! `bitrix` namespaces belong to the core, and the path does not leave the component folder.

use std::path::Path;

use bystrex_core::layout::{self, COMPONENT_FILE};
use bystrex_migrate::component_draft;
use bystrex_migrate::plugin::{self, MAX_SOURCE};
use bystrex_migrate::plugin_draft;

use crate::migrate_template::append_migration;

/// `ns:name` → the component folder in the project, if the name is valid.
fn own_dir(name: &str) -> Option<String> {
    let (ns, local) = layout::own_component(name)?;
    Some(layout::own_component_dir(ns, local))
}

/// A template name the template loader will find: it skips hidden folders
/// except `.default`.
pub(crate) fn usable_template(tpl: &str) -> bool {
    !tpl.starts_with('.') || tpl == layout::DEFAULT_COMPONENT_TEMPLATE
}

/// Draft `component.js` from `component.php`/`class.php`.
pub fn component(root: &Path, name: &str, rel: &Path) -> String {
    let shown = rel.display().to_string();
    let Some(dir) = own_dir(name) else {
        return format!("{shown}: component {name} is not migrated automatically (a core name or an invalid one), port it by hand");
    };
    let target_rel = format!("{dir}/{COMPONENT_FILE}");
    let target = root.join(&target_rel);
    if target.exists() {
        return format!("{shown}: {target_rel} already exists, left as is");
    }
    let src = match std::fs::read_to_string(root.join(rel)) {
        Ok(src) if src.len() <= MAX_SOURCE => src,
        Ok(_) => return format!("{shown}: the file is too large, port it by hand"),
        Err(error) => return format!("{shown}: not read — {error}"),
    };
    let analysis = match plugin::analyze(&src) {
        Ok(analysis) => analysis,
        Err(error) => return format!("{shown}: not parsed — {error}"),
    };
    let draft = component_draft::draft(&shown, &src, &analysis);
    let written = target
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&target, &draft));
    if let Err(error) = written {
        return format!("{shown}: {target_rel} not written — {error}");
    }
    let summary = analysis.summary(&draft);
    let section = plugin_draft::markdown(&shown, &target_rel, &analysis, &summary);
    if let Err(error) = append_migration(root, &section) {
        return format!("{shown}: MIGRATION.md not updated — {error:#}");
    }
    format!(
        "Component {name} → {target_rel}: MIGRATE places {}",
        summary.migrate_marks
    )
}

/// A custom component template: `templates/<template>/template.php` → `template.html`.
pub fn template(root: &Path, rel: &Path, name: &str, tpl: &str) -> String {
    let shown = rel.display().to_string();
    let (Some(dir), Some(_), true) = (
        own_dir(name),
        layout::component_folder(name.split(':').nth(1).unwrap_or(""), tpl),
        usable_template(tpl),
    ) else {
        return format!("{shown}: invalid name {name}/{tpl}, port it by hand");
    };
    let target_rel = format!("{dir}/templates/{tpl}");
    let target = root.join(&target_rel);
    if target.exists() {
        return format!("{shown}: {target_rel} already exists, left as is");
    }
    let Some(source) = rel.parent().map(|p| root.join(p)) else {
        return format!("{shown}: no template folder");
    };
    match bystrex_migrate::convert_dir(&source, &target, false) {
        Ok(report) => {
            let title = format!("Component template {name}/{tpl}");
            if let Err(error) = append_migration(root, &report.markdown(&title)) {
                return format!("{shown}: MIGRATION.md not updated — {error:#}");
            }
            format!(
                "{title} → {target_rel}: MIGRATE places {}",
                report.notes.len()
            )
        }
        Err(error) => format!("{shown}: not migrated — {error}"),
    }
}

/// `bystrex migrate template <custom component folder>`: `…/components/acme/promo/` with
/// `component.php` or `class.php` → a draft and templates in the project `dir`.
/// Exit code 1 means MIGRATE places are left in the draft.
pub fn run_dir(dir: &Path, source: &Path) -> anyhow::Result<std::process::ExitCode> {
    use anyhow::Context;
    let name = || -> Option<String> {
        let local = source.file_name()?.to_str()?;
        let ns = source.parent()?.file_name()?.to_str()?;
        Some(format!("{ns}:{local}"))
    };
    let name = name().context("could not get the component name from the path")?;
    own_dir(&name).with_context(|| {
        format!("{name}: the namespace is lowercase ASCII letters, digits and \"_\", not bx and not bitrix")
    })?;
    anyhow::ensure!(
        dir.join("bystrex.toml").is_file(),
        "site not found: run in the site folder or pass --dir"
    );
    let main = ["class.php", "component.php"]
        .iter()
        .map(|f| source.join(f))
        .find(|p| p.is_file())
        .context("the folder has no component.php or class.php")?;
    println!("{}", component(dir, &name, &main));
    let mut templates: Vec<_> = std::fs::read_dir(source.join("templates"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    templates.sort();
    for tpl in templates {
        let file = source.join("templates").join(&tpl).join("template.php");
        if file.is_file() {
            println!("{}", template(dir, &file, &name, &tpl));
        }
    }
    Ok(std::process::ExitCode::from(1))
}
