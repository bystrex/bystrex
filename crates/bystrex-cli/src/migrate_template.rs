//! `bystrex migrate template`: Bitrix component template → site Jinja template.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Context;
use bystrex_core::Project;

/// Component and template from the folder path: `…/news.list/templates/.default`
/// (component folder) or `…/components/bitrix/news.list/.default` (site template).
pub fn names(source: &Path) -> Option<(String, String)> {
    let parts: Vec<String> = source
        .components()
        .filter_map(|c| c.as_os_str().to_str().map(str::to_owned))
        .collect();
    let template = parts.last()?.clone();
    let parent = parts.get(parts.len().checked_sub(2)?)?;
    let component = if parent == "templates" {
        parts.get(parts.len().checked_sub(3)?)?.clone()
    } else {
        parent.clone()
    };
    Some((component, template))
}

/// A custom component template (namespace other than `bitrix`): component folder
/// `…/components/acme/promo/templates/<template>` → `local/components/acme/promo/templates/<template>`,
/// site template `…/components/acme/promo/<template>` → `components/acme/promo/<template>`.
fn own_target(project: &Project, source: &Path) -> Option<PathBuf> {
    use bystrex_core::layout::{component_folder, own_component, own_component_dir};
    let parts: Vec<&str> = source.iter().filter_map(|c| c.to_str()).collect();
    let at = parts.iter().rposition(|p| *p == "components")?;
    let (target, name, tpl) = match &parts[at + 1..] {
        [ns, name, "templates", tpl] => (
            project
                .root
                .join(own_component_dir(ns, name))
                .join("templates")
                .join(tpl),
            format!("{ns}:{name}"),
            *tpl,
        ),
        [ns, name, tpl] => (
            project
                .template_dir()
                .join("components")
                .join(ns)
                .join(name)
                .join(tpl),
            format!("{ns}:{name}"),
            *tpl,
        ),
        _ => return None,
    };
    let (_, local) = own_component(&name)?;
    component_folder(local, tpl)?;
    if !crate::migrate_component::usable_template(tpl) {
        return None;
    }
    Some(target)
}

/// Translating a PHP page for import (`PageConvert`): notes carry line numbers.
pub fn page(src: &str) -> Result<bystrex_core::migrate::ConvertedPage, String> {
    let done = bystrex_migrate::page(src).map_err(|e| format!("PHP not parsed: {e}"))?;
    Ok(bystrex_core::migrate::ConvertedPage {
        title: done.title,
        description: done.description,
        properties: done.properties,
        body: done.jinja,
        notes: done
            .notes
            .into_iter()
            .map(|n| format!("line {}: {}", n.line, n.text))
            .collect(),
    })
}

/// Appends a section to the project's `MIGRATION.md`.
pub fn append_migration(dir: &Path, section: &str) -> anyhow::Result<()> {
    let path = dir.join("MIGRATION.md");
    let mut text =
        std::fs::read_to_string(&path).unwrap_or_else(|_| "# Migrating from Bitrix\n\n".to_owned());
    text.push_str(section);
    text.push('\n');
    std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))
}

pub fn run(
    dir: &Path,
    source: &Path,
    to: Option<PathBuf>,
    force: bool,
    json: bool,
) -> anyhow::Result<ExitCode> {
    let source = source
        .canonicalize()
        .with_context(|| format!("no folder {}", source.display()))?;
    // A site template folder: header and footer → `layout.html`.
    if source.join("header.php").is_file() {
        anyhow::ensure!(!json, "--json is not supported for a site template");
        return crate::migrate_site_template::run_dir(dir, &source, to, force);
    }
    // A custom component folder: its logic and all its templates at once.
    if ["component.php", "class.php"]
        .iter()
        .any(|f| source.join(f).is_file())
    {
        anyhow::ensure!(to.is_none(), "--to is not supported for a component folder");
        return crate::migrate_component::run_dir(dir, &source);
    }
    let (component, template) =
        names(&source).context("could not get the component and template name from the path")?;
    let folder = bystrex_core::layout::component_folder(&component, &template)
        .with_context(|| format!("invalid name: {component}/{template}"))?;
    let target = match to {
        Some(to) => to,
        None => {
            let project =
                Project::load(dir).context("the site did not load (pass --dir or --to)")?;
            own_target(&project, &source).unwrap_or_else(|| project.template_dir().join(&folder))
        }
    };
    let report = bystrex_migrate::convert_dir(&source, &target, force)?;
    let title = format!("Template {component}/{template}");
    if dir.join("bystrex.toml").is_file() {
        append_migration(dir, &report.markdown(&title))?;
    }
    if json {
        let notes: Vec<_> = report
            .notes
            .iter()
            .map(|(file, n)| serde_json::json!({ "file": file, "line": n.line, "text": n.text }))
            .collect();
        let out = serde_json::json!({
            "component": component,
            "template": template,
            "target": target,
            "written": report.written,
            "notes": notes,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!("{title} → {}", target.display());
        for path in &report.written {
            println!("  written {}", path.display());
        }
        for (file, note) in &report.notes {
            println!("  MIGRATE {file}:{} — {}", note.line, note.text);
        }
        if report.notes.is_empty() {
            println!("Migrated without manual edits.");
        }
    }
    Ok(if report.notes.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

#[cfg(test)]
mod tests {
    use super::names;
    use std::path::Path;

    #[test]
    fn names_from_both_layouts() {
        assert_eq!(
            names(Path::new(
                "/x/bitrix/components/bitrix/news.list/templates/.default"
            )),
            Some(("news.list".into(), ".default".into()))
        );
        assert_eq!(
            names(Path::new(
                "/x/local/templates/main/components/bitrix/news.detail/flat"
            )),
            Some(("news.detail".into(), "flat".into()))
        );
    }
}
