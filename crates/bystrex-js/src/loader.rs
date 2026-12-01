//! Loading site plugins from a directory and the list of events to subscribe to.

use std::path::Path;
use std::sync::Arc;

use bystrex_core::config::ModulesConfig;
use bystrex_core::events::{Module, EVENTS};
use serde_json::Value;

use crate::{load_source, Host, Limits, Plugin, PluginError};

/// Loads every `*.js` in the project directory `rel` in alphabetical order. An error
/// in one plugin does not stop the others. File names in errors are relative to the project root.
pub fn load_dir(
    root: &Path,
    rel: &str,
    modules: &ModulesConfig,
    host: Arc<dyn Host>,
    limits: Limits,
) -> (Vec<Plugin>, Vec<PluginError>) {
    let mut files: Vec<_> = std::fs::read_dir(root.join(rel))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "js"))
        .collect();
    files.sort();
    let mut plugins = Vec::new();
    let mut errors = Vec::new();
    for path in files {
        let file = path
            .file_name()
            .map(|n| format!("{rel}/{}", n.to_string_lossy()))
            .unwrap_or_default();
        let loaded = std::fs::read_to_string(&path)
            .map_err(|e| PluginError {
                file: file.clone(),
                line: None,
                message: e.to_string(),
            })
            .and_then(|source| load_source(&file, &source, modules, host.clone(), limits));
        match loaded {
            Ok(plugin) => plugins.push(plugin),
            Err(error) => errors.push(error),
        }
    }
    (plugins, errors)
}

/// Site components: `local/components/<vendor>/<name>/component.js`. A file
/// that does not declare a component (`bystrex.component`) is an error. Returns
/// the name `vendor:name` and the plugin.
pub fn load_components(
    root: &Path,
    modules: &ModulesConfig,
    host: Arc<dyn Host>,
    limits: Limits,
) -> (Vec<(String, Plugin)>, Vec<PluginError>) {
    use bystrex_core::layout::{own_component, own_component_dir, COMPONENTS, COMPONENT_FILE};
    let names = |dir: &Path| -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| e.file_name().to_str().map(str::to_owned))
            .collect();
        names.sort();
        names
    };
    let mut components = Vec::new();
    let mut errors = Vec::new();
    for ns in names(&root.join(COMPONENTS)) {
        for local in names(&root.join(COMPONENTS).join(&ns)) {
            let name = format!("{ns}:{local}");
            let path = root
                .join(COMPONENTS)
                .join(&ns)
                .join(&local)
                .join(COMPONENT_FILE);
            // A directory without component.js holds only templates or component files.
            if !path.is_file() {
                continue;
            }
            let file = format!("{}/{COMPONENT_FILE}", own_component_dir(&ns, &local));
            let fail = |message: String| PluginError {
                file: file.clone(),
                line: None,
                message,
            };
            if own_component(&name).is_none() {
                errors.push(fail(format!(
                    "component name {name}: the namespace is lowercase ASCII letters, \
                     digits and \"_\", not bx and not bitrix; the name is ASCII letters, digits, \"_\", \"-\", \".\""
                )));
                continue;
            }
            let loaded = std::fs::read_to_string(&path)
                .map_err(|e| fail(e.to_string()))
                .and_then(|source| load_source(&file, &source, modules, host.clone(), limits));
            match loaded {
                Ok(plugin) if plugin.component => components.push((name, plugin)),
                Ok(_) => errors.push(fail(
                    "the component is not declared: call bystrex.component((arParams) => arResult)"
                        .to_owned(),
                )),
                Err(error) => errors.push(error),
            }
        }
    }
    (components, errors)
}

/// Bitrix events for `AddEventHandler`: public name → Bystrex event.
pub(crate) fn bitrix_events() -> String {
    let map: serde_json::Map<String, Value> = EVENTS
        .iter()
        .flat_map(|def| {
            def.bitrix
                .iter()
                .map(|b| ((*b).to_owned(), Value::String(def.name.to_owned())))
        })
        .collect();
    Value::Object(map).to_string()
}

/// Event names for `bystrex.on`: event → empty, or the reason it is unavailable.
pub(crate) fn allowed_events(modules: &ModulesConfig) -> String {
    let map: serde_json::Map<String, Value> = EVENTS
        .iter()
        .map(|def| {
            let enabled = match def.module {
                None => true,
                Some(Module::Catalog) => modules.catalog,
                Some(Module::Shop) => modules.shop,
            };
            let reason = if enabled {
                String::new()
            } else {
                format!(
                    "event \"{}\" is available only when its module is enabled",
                    def.name
                )
            };
            (def.name.to_owned(), Value::String(reason))
        })
        .collect();
    Value::Object(map).to_string()
}
