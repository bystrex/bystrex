//! Migrating the previous site's code right during import. `code` records
//! are copied into `legacy/local/…`; from there:
//!
//! - `legacy/local/php_interface/<name>.php` → draft `local/php_interface/<name>.js`;
//! - `legacy/local/templates/<template>/components/<namespace>/<component>/<template>/`
//!   → a component template in `local/templates/<template>/`, like `bystrex migrate template`;
//!   a complex component template (`news.php`, `detail.php`…) comes with its nested templates;
//! - `legacy/local/templates/<template>/header.php` and `footer.php` → the site template's
//!   `layout.html` (`crate::migrate_site_template`);
//! - areas of the shared folder `legacy/local/templates/.default/include_areas/…`
//!   → `local/templates/.default/include_areas/….html`;
//! - a custom component `legacy/local/components/<namespace>/<name>/` → draft
//!   `local/components/<namespace>/<name>/component.js` and its templates.
//!
//! Whatever already exists in the project is left alone: someone may have started editing it.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use bystrex_core::areas::TEMPLATE_AREA_DIRS;
use bystrex_core::layout::{self, PHP_INTERFACE};
use bystrex_core::migrate_code::LEGACY;
use bystrex_core::sites::check::is_template_name;
use bystrex_core::Project;

use crate::migrate_plugin::{draft_name, legacy_source};

/// Path parts from `legacy/local/`: `["php_interface", "init.php"]`.
fn parts(rel: &Path) -> Option<Vec<&str>> {
    let mut parts = Vec::new();
    for c in rel.components() {
        match c {
            Component::Normal(s) => parts.push(s.to_str()?),
            _ => return None,
        }
    }
    let rest = parts.strip_prefix(&[LEGACY, "local"])?;
    Some(rest.to_vec())
}

/// Migrates what can be migrated mechanically. Returns lines for output.
pub fn convert(root: &Path, written: &[PathBuf]) -> Vec<String> {
    let project = Project::load(root).ok();
    let modules = project
        .as_ref()
        .map(|p| p.config.modules.clone())
        .unwrap_or_default();
    let mut lines = Vec::new();
    let mut templates = BTreeSet::new();
    let mut own = std::collections::BTreeMap::new();
    let mut own_templates = BTreeSet::new();
    let mut sites = BTreeSet::new();
    let mut shared = Vec::new();
    for rel in written {
        let Some(parts) = parts(rel) else { continue };
        match parts.as_slice() {
            ["php_interface", file] if file.ends_with(".php") => {
                lines.push(plugin(root, &modules, rel));
            }
            ["templates", ".default", dir, _, ..]
                if TEMPLATE_AREA_DIRS.contains(dir)
                    && rel.extension().is_some_and(|e| e == "php") =>
            {
                shared.push(rel.clone());
            }
            ["templates", site, "header.php"] => {
                if let Some(dir) = rel.parent() {
                    sites.insert((dir.to_owned(), site.to_string()));
                }
            }
            // A complex component template has pages `news.php`, `detail.php`…
            // instead of `template.php`; the folder is migrated once.
            ["templates", site, "components", ns, comp, tpl, page]
                if *page == "template.php" || bystrex_migrate::COMPLEX_PAGES.contains(page) =>
            {
                let Some(folder) = rel.parent() else { continue };
                templates.insert((
                    folder.to_owned(),
                    site.to_string(),
                    ns.to_string(),
                    comp.to_string(),
                    tpl.to_string(),
                ));
            }
            ["components", ns, name, file @ ("component.php" | "class.php")] => {
                // In Bitrix `class.php` takes precedence over `component.php`.
                let key = format!("{ns}:{name}");
                if *file == "class.php" || !own.contains_key(&key) {
                    own.insert(key, rel.clone());
                }
            }
            ["components", ns, name, "templates", tpl, "template.php"] => {
                own_templates.insert((rel.clone(), format!("{ns}:{name}"), tpl.to_string()));
            }
            _ => {}
        }
    }
    for (folder, site, ns, comp, tpl) in templates {
        let names = Names {
            site: &site,
            ns: &ns,
            comp: &comp,
            tpl: &tpl,
        };
        lines.push(template(root, project.as_ref(), &folder, &names));
    }
    for (name, rel) in own {
        lines.push(crate::migrate_component::component(root, &name, &rel));
    }
    for (rel, name, tpl) in own_templates {
        lines.push(crate::migrate_component::template(root, &rel, &name, &tpl));
    }
    // Site templates go after component templates: missing block templates
    // are taken from the main template and must not take the place of migrated ones.
    for (dir, name) in sites {
        lines.push(crate::migrate_site_template::convert(root, &root.join(dir), &name).0);
    }
    for rel in shared {
        lines.push(crate::migrate_site_template::shared_area(root, &rel));
    }
    lines
}

fn plugin(root: &Path, modules: &bystrex_core::config::ModulesConfig, rel: &Path) -> String {
    let shown = rel.display().to_string();
    let Ok(name) = draft_name(rel) else {
        return format!("{shown}: the name does not fit a draft, port it by hand");
    };
    let target = root.join(PHP_INTERFACE).join(&name);
    if target.exists() {
        return format!("{shown}: {PHP_INTERFACE}/{name} already exists, left as is");
    }
    let src = match std::fs::read_to_string(root.join(rel)) {
        Ok(src) => src,
        Err(error) => return format!("{shown}: not read — {error}"),
    };
    match legacy_source(root, modules, &shown, &src, &target) {
        Ok(done) => format!(
            "{shown} → {PHP_INTERFACE}/{name}: handlers {}, MIGRATE places {}",
            done.summary.handlers, done.summary.migrate_marks
        ),
        Err(error) => format!("{shown}: not migrated — {error:#}"),
    }
}

/// Whose component template it is: site template, namespace, component, template name.
struct Names<'a> {
    site: &'a str,
    ns: &'a str,
    comp: &'a str,
    tpl: &'a str,
}

/// A component template inside the site template `local/templates/<site template>/`:
/// `bitrix:*` is a core block (`components/bx/…`, `breadcrumb` → `breadcrumbs`),
/// anything else is a custom site component (`components/<namespace>/…`). `rel` is the
/// template folder from the project root.
fn template(root: &Path, project: Option<&Project>, rel: &Path, names: &Names) -> String {
    let Names {
        site,
        ns,
        comp,
        tpl,
    } = *names;
    let shown = rel.display().to_string();
    let Some(project) = project else {
        return format!("{shown}: the site did not load, the template is not migrated");
    };
    if !is_template_name(site) {
        return format!("{shown}: invalid site template name {site}, port it by hand");
    }
    let folder = match ns {
        "bitrix" => {
            let block = bystrex_core::core_blocks::resolve(comp).unwrap_or(comp);
            layout::component_folder(block, tpl)
        }
        _ => layout::own_component(&format!("{ns}:{comp}"))
            .and(layout::component_folder(comp, tpl))
            .map(|_| format!("components/{ns}/{comp}/{tpl}")),
    };
    let folder = folder.filter(|_| crate::migrate_component::usable_template(tpl));
    let Some(folder) = folder else {
        return format!("{shown}: invalid name {ns}:{comp}/{tpl}, port it by hand");
    };
    let target = project.template_dir_of(site).join(&folder);
    let target_rel = format!("{}/{folder}", layout::template_dir(site));
    if target.exists() {
        return format!("{shown}: {target_rel} already exists, left as is");
    }
    match bystrex_migrate::convert_dir(&root.join(rel), &target, false) {
        Ok(report) => {
            let title = format!("Template {comp}/{tpl}");
            if let Err(error) =
                crate::migrate_template::append_migration(root, &report.markdown(&title))
            {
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

#[cfg(test)]
mod tests {
    use super::parts;
    use std::path::Path;

    #[test]
    fn only_legacy_local_paths() {
        assert_eq!(
            parts(Path::new("legacy/local/php_interface/init.php")),
            Some(vec!["php_interface", "init.php"])
        );
        assert_eq!(parts(Path::new("local/php_interface/init.php")), None);
        assert_eq!(parts(Path::new("legacy/local/../x.php")), None);
    }
}
