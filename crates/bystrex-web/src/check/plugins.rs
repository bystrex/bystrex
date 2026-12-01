//! Checking site code: every `local/php_interface/*.js` file and every enabled
//! module runs in a sandbox without access to site data, as at server start.
//! Custom components (`local/components/<ns>/<name>/component.js`)
//! and `result_modifier.js` in template folders are loaded the same way but not called:
//! their data depends on the site.

use std::path::Path;
use std::sync::Arc;

use bystrex_core::events::EVENTS;
use bystrex_core::layout::{
    own_component, own_component_dir, COMPONENTS, COMPONENT_FILE, PHP_INTERFACE, RESULT_MODIFIER,
};
use bystrex_core::package::Package;
use bystrex_core::{Diagnostic, Project};
use bystrex_js::{Limits, NoHost, PluginError};

pub(super) async fn check(project: &Project, diagnostics: &mut Vec<Diagnostic>) {
    let root = project.root.clone();
    let modules = project.config.modules.clone();
    let packages: Vec<Package> = project
        .packages
        .iter()
        .filter(|p| p.enabled)
        .cloned()
        .collect();
    let loaded = tokio::task::spawn_blocking(move || {
        let host = Arc::new(NoHost);
        let mut errors = bystrex_js::load_dir(
            &root,
            PHP_INTERFACE,
            &modules,
            host.clone(),
            Limits::default(),
        )
        .1;
        errors.extend(
            bystrex_js::load_components(&root, &modules, host.clone(), Limits::default()).1,
        );
        errors
            .extend(bystrex_js::load_modifiers(&root, &modules, host.clone(), Limits::default()).1);
        for package in packages {
            let sources = package
                .sources()
                .into_iter()
                .filter_map(|f| {
                    let text = std::fs::read_to_string(package.dir.join(&f)).ok()?;
                    Some((package.rel(&f), text))
                })
                .collect();
            let name = package.rel("");
            let loaded = bystrex_js::load_sources(
                name.trim_end_matches('/'),
                sources,
                &modules,
                host.clone(),
                Limits::default(),
                Some(package.id()),
            );
            errors.extend(loaded.err());
        }
        errors
    })
    .await;
    migrate_marks(&project.root, diagnostics);
    match loaded {
        Ok(errors) => diagnostics.extend(errors.iter().map(diagnostic)),
        Err(error) => diagnostics.push(Diagnostic::error(
            "BX801",
            PHP_INTERFACE,
            format!("site code not checked: {error}"),
        )),
    }
}

/// Code files where `bystrex migrate template` leaves marks: `local/php_interface/*.js`
/// and `component.js` of custom components. Paths from the project root, in order.
fn legacy_files(root: &Path) -> Vec<String> {
    let names = |dir: &Path| -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort();
        names
    };
    let mut files: Vec<String> = names(&root.join(PHP_INTERFACE))
        .into_iter()
        .filter(|n| n.ends_with(".js"))
        .map(|n| format!("{PHP_INTERFACE}/{n}"))
        .collect();
    for ns in names(&root.join(COMPONENTS)) {
        for name in names(&root.join(COMPONENTS).join(&ns)) {
            if own_component(&format!("{ns}:{name}")).is_some() {
                files.push(format!(
                    "{}/{COMPONENT_FILE}",
                    own_component_dir(&ns, &name)
                ));
            }
        }
    }
    for folder in bystrex_js::modifier_folders(root) {
        files.push(format!("{folder}/{RESULT_MODIFIER}"));
    }
    files
}

/// BX806: `// MIGRATE:` places left by `bystrex migrate template`.
fn migrate_marks(root: &Path, diagnostics: &mut Vec<Diagnostic>) {
    for file in legacy_files(root) {
        let path = root.join(&file);
        if !path.is_file() || path.is_symlink() {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for (i, line) in text.lines().enumerate() {
            let Some(note) = line.trim_start().strip_prefix("// MIGRATE:") else {
                continue;
            };
            diagnostics.push(
                Diagnostic::warning("BX806", file.clone(), format!("not migrated:{note}"))
                    .at_line(u32::try_from(i + 1).ok())
                    .with_hint("rewrite the place in JS and delete the MIGRATE comment"),
            );
        }
    }
}

fn diagnostic(error: &PluginError) -> Diagnostic {
    let file = error.file.clone();
    if !error.is_unknown_event() {
        return Diagnostic::error("BX801", file, error.message.clone())
            .at_line(error.line)
            .with_hint("the file runs at startup: syntax, top-level code and event subscriptions");
    }
    let hint = match error.event_name().and_then(nearest) {
        Some(name) => format!("perhaps you meant \"{name}\"; the event list is in bystrex.d.ts"),
        None => "the event list is in local/php_interface/bystrex.d.ts and AGENTS.md".to_owned(),
    };
    Diagnostic::error("BX802", file, error.message.clone())
        .at_line(error.line)
        .with_hint(hint)
}

/// The closest existing event by spelling, if the typo is small.
fn nearest(name: &str) -> Option<&'static str> {
    super::nearest(name, EVENTS.iter().map(|e| e.name))
}

#[cfg(test)]
mod tests {
    #[test]
    fn suggests_close_event() {
        assert_eq!(
            super::nearest("before:element.sav"),
            Some("before:element.save")
        );
        assert_eq!(super::nearest("on:something"), None);
    }
}
