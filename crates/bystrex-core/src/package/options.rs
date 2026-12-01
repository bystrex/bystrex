//! Module setting values: `settings/modules/<id>.toml`, secrets in
//! `data/secrets/<id>.toml` (not in git). Values are strings, as in Bitrix:
//! checkboxes are `Y`/`N`, numbers are text.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::Package;

/// File of regular values.
pub fn values_path(root: &Path, id: &str) -> PathBuf {
    root.join("settings")
        .join("modules")
        .join(format!("{id}.toml"))
}

/// File of secrets.
pub fn secrets_path(root: &Path, id: &str) -> PathBuf {
    root.join("data").join("secrets").join(format!("{id}.toml"))
}

pub(crate) fn read_file(path: &Path) -> BTreeMap<String, String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    let Ok(table) = text.parse::<toml::Table>() else {
        tracing::warn!(file = %path.display(), "module settings not parsed");
        return BTreeMap::new();
    };
    table
        .into_iter()
        .map(|(k, v)| {
            let text = match v {
                toml::Value::String(s) => s,
                toml::Value::Boolean(b) => if b { "Y" } else { "N" }.to_owned(),
                other => other.to_string(),
            };
            (k, text)
        })
        .collect()
}

/// Setting values: defaults from `options.toml`, saved ones on top.
/// Only declared codes; other keys in the files are not visible.
pub fn read(root: &Path, package: &Package) -> BTreeMap<String, String> {
    let saved = read_file(&values_path(root, package.id()));
    let secrets = read_file(&secrets_path(root, package.id()));
    package
        .manifest
        .options
        .iter()
        .map(|o| {
            let from = if o.secret { &secrets } else { &saved };
            let value = from
                .get(&o.code)
                .cloned()
                .or_else(|| o.default.clone())
                .unwrap_or_default();
            (o.code.clone(), value)
        })
        .collect()
}

pub(crate) fn write_file(path: &Path, values: &BTreeMap<String, String>) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let table: toml::Table = values
        .iter()
        .map(|(k, v)| (k.clone(), toml::Value::String(v.clone())))
        .collect();
    std::fs::write(path, table.to_string())
}

/// Saves values; secrets separately. Codes missing from `options.toml`
/// are skipped.
pub fn write(
    root: &Path,
    package: &Package,
    values: &BTreeMap<String, String>,
) -> std::io::Result<()> {
    let mut plain = BTreeMap::new();
    let mut secret = BTreeMap::new();
    for o in &package.manifest.options {
        if let Some(value) = values.get(&o.code) {
            let to = if o.secret { &mut secret } else { &mut plain };
            to.insert(o.code.clone(), value.clone());
        }
    }
    write_file(&values_path(root, package.id()), &plain)?;
    if !secret.is_empty() {
        write_file(&secrets_path(root, package.id()), &secret)?;
    }
    Ok(())
}
