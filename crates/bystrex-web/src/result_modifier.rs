//! `result_modifier.js` in a component template folder: the handler edits `arResult`
//! before rendering, like `result_modifier.php` in Bitrix. The folder is the one the
//! loader takes `template.html` from: a foreign template's handler is not called.

use std::path::Path;

use bystrex_core::layout::RESULT_MODIFIER;
use minijinja::{Error, ErrorKind};
use serde_json::{json, Value as Json};

use crate::blocks::DataSource;
use crate::own_component::Registry;

/// The first folder (from the project root) that has `template.html`.
pub(crate) fn folder(root: &Path, candidates: &[String]) -> Option<String> {
    candidates
        .iter()
        .find(|c| crate::file_stamps::stamp(&root.join(c).join("template.html"), true).is_some())
        .cloned()
}

/// Component template folders in search order: the site template, the shared `.default`.
pub(crate) fn site_folders(site_path: &str, folder: &str) -> Vec<String> {
    let site = site_path.trim_start_matches('/');
    if site.split('/').any(|s| s == ".." || s.is_empty()) {
        return Vec::new();
    }
    vec![
        format!("{site}/{folder}"),
        format!(
            "{}/{}/{folder}",
            bystrex_core::layout::TEMPLATES,
            bystrex_core::layout::DEFAULT_COMPONENT_TEMPLATE
        ),
    ]
}

/// Calling a handler from the registry; no handler means `arResult` as is.
pub(crate) fn call(
    registry: &Registry,
    handle: &tokio::runtime::Handle,
    folder: &str,
    result: Json,
    params: &Json,
) -> Result<Json, String> {
    let plugin = registry
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(folder)
        .cloned();
    match plugin {
        None => Ok(result),
        Some(plugin) => handle
            .block_on(plugin.component(&json!({ "arResult": result, "arParams": params })))
            .map_err(|e| format!("{folder}/{RESULT_MODIFIER}: {e}")),
    }
}

/// `arResult` after the handler of folder `folder`; `None` means a `bystrex check` trial
/// render with a handler: there is no data, the block is output empty.
pub(crate) fn apply(
    source: &dyn DataSource,
    folder: Option<&str>,
    result: Json,
    params: &Json,
) -> Result<Option<Json>, Error> {
    let Some(folder) = folder else {
        return Ok(Some(result));
    };
    source
        .modify(folder, result, params)
        .map_err(|e| Error::new(ErrorKind::InvalidOperation, e))
}
