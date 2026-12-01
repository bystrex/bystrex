//! `result_modifier.js` in a component template directory (like `result_modifier.php`
//! in Bitrix): adjusts `arResult` before the template. Directories:
//!
//! - `local/templates/<site template>/components/<vendor>/<component>/<template>/`;
//! - `local/components/<vendor>/<name>/templates/<template>/`.
//!
//! The file must call `bystrex.resultModifier(fn)`. Symlinks and hidden directories
//! (except `.default`) are skipped, the same way the template loader skips them.

use std::path::Path;
use std::sync::Arc;

use bystrex_core::config::ModulesConfig;
use bystrex_core::layout::{COMPONENTS, DEFAULT_COMPONENT_TEMPLATE, RESULT_MODIFIER, TEMPLATES};

use crate::{load_source, Host, Limits, Plugin, PluginError};

/// Directories inside `dir` with valid names, in alphabetical order.
fn dirs(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .filter(|n| {
            (!n.starts_with('.') || n == DEFAULT_COMPONENT_TEMPLATE)
                && n.len() <= 64
                && n.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
        })
        .collect();
    names.sort();
    names
}

/// Component template directories, relative to the project root, that may hold a modifier.
pub fn modifier_folders(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for site in dirs(&root.join(TEMPLATES)) {
        let base = format!("{TEMPLATES}/{site}/components");
        for ns in dirs(&root.join(&base)) {
            for comp in dirs(&root.join(&base).join(&ns)) {
                for tpl in dirs(&root.join(&base).join(&ns).join(&comp)) {
                    out.push(format!("{base}/{ns}/{comp}/{tpl}"));
                }
            }
        }
    }
    for ns in dirs(&root.join(COMPONENTS)) {
        for name in dirs(&root.join(COMPONENTS).join(&ns)) {
            let base = format!("{COMPONENTS}/{ns}/{name}/templates");
            for tpl in dirs(&root.join(&base)) {
                out.push(format!("{base}/{tpl}"));
            }
        }
    }
    out
}

/// Loads `result_modifier.js` handlers. Returns the template directory relative to the
/// project root (`local/templates/main/components/bx/news.list/.default`) and the plugin.
pub fn load_modifiers(
    root: &Path,
    modules: &ModulesConfig,
    host: Arc<dyn Host>,
    limits: Limits,
) -> (Vec<(String, Plugin)>, Vec<PluginError>) {
    let mut loaded = Vec::new();
    let mut errors = Vec::new();
    for folder in modifier_folders(root) {
        let file = format!("{folder}/{RESULT_MODIFIER}");
        let path = root.join(&file);
        if !path.is_file() || path.is_symlink() {
            continue;
        }
        let plugin = std::fs::read_to_string(&path)
            .map_err(|e| PluginError {
                file: file.clone(),
                line: None,
                message: e.to_string(),
            })
            .and_then(|source| load_source(&file, &source, modules, host.clone(), limits));
        match plugin {
            Ok(plugin) if plugin.component => loaded.push((folder, plugin)),
            Ok(_) => errors.push(PluginError {
                file,
                line: None,
                message: "the handler is not declared: call bystrex.resultModifier((arResult, arParams) => arResult)"
                    .to_owned(),
            }),
            Err(error) => errors.push(error),
        }
    }
    (loaded, errors)
}
