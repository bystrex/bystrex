//! Third-party modules: `local/modules/<vendor>.<module>/`.
//!
//! The layout is like a 1C-Bitrix module: `install/module.toml` (id, version, permissions),
//! `include.js`, `options.toml`, `admin/menu.toml`, `admin/<page>.js`, `lib/`.
//! Whatever is not in `install/module.toml`, the module does not get.

mod enable;
mod manifest;
mod menu;
pub mod options;

use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;

use crate::config::Config;
use crate::diag::{line_of_offset, Diagnostic};
use crate::layout::MODULES;

pub use enable::set_enabled;
pub use manifest::{
    problems, IblockAccess, Manifest, MenuFile, ModuleFile, ModuleInfo, OptionDef, OptionType,
    OptionsFile, Permissions, Rights,
};
pub use menu::{page_of, MenuEntry, GLOBAL_MENUS};

/// Core API version that `module.bystrex` is checked against.
pub const API_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Module description: like `install/index.php` and `install/version.php`.
pub const MANIFEST: &str = "install/module.toml";
/// Entry point: like `include.php`.
pub const ENTRY: &str = "include.js";
/// Module settings: like `options.php` and `default_option.php`.
pub const OPTIONS: &str = "options.toml";
/// Admin menu items: like `admin/menu.php`.
pub const MENU: &str = "admin/menu.toml";
/// The module's infoblocks.
pub const SCHEMA_DIR: &str = "install/schema";

/// A module read from disk.
#[derive(Debug, Clone, PartialEq)]
pub struct Package {
    pub dir: PathBuf,
    pub manifest: Manifest,
    /// Disabled in `bystrex.toml` or failed validation.
    pub enabled: bool,
}

impl Package {
    pub fn id(&self) -> &str {
        &self.manifest.module.id
    }

    /// Prefix of infoblock codes and admin pages: `acme.delivery` → `acme_delivery_`.
    pub fn code_prefix(&self) -> String {
        code_prefix(self.id())
    }

    /// Default permission for a group without its own row.
    pub fn default_letter(&self) -> char {
        self.manifest
            .rights
            .as_ref()
            .and_then(|r| r.default.chars().next())
            .unwrap_or('D')
    }

    /// Code files in execution order: `lib/*.js`, `include.js`, `admin/*.js`
    /// (paths from the module folder).
    pub fn sources(&self) -> Vec<String> {
        let mut out = js_files(&self.dir, "lib");
        out.push(ENTRY.to_owned());
        out.extend(js_files(&self.dir, "admin"));
        out
    }

    /// Path of a module file from the project root, for messages.
    pub fn rel(&self, file: &str) -> String {
        format!("{MODULES}/{}/{file}", self.id())
    }
}

fn js_files(dir: &Path, sub: &str) -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(dir.join(sub))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "js"))
        .filter_map(|p| {
            p.file_name()
                .map(|n| format!("{sub}/{}", n.to_string_lossy()))
        })
        .collect();
    files.sort();
    files
}

pub fn code_prefix(id: &str) -> String {
    format!("{}_", id.replace('.', "_"))
}

/// `vendor.module`: lowercase ASCII letters, digits, `_`; exactly one dot.
pub fn valid_id(id: &str) -> bool {
    let mut parts = id.split('.');
    let ok = |p: Option<&str>| {
        p.is_some_and(|p| {
            !p.is_empty()
                && p.starts_with(|c: char| c.is_ascii_lowercase())
                && p.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        })
    };
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

/// Reads a module TOML file; an error gives a diagnostic and `None`.
fn read_toml<T: DeserializeOwned>(
    path: &Path,
    rel: &str,
    diags: &mut Vec<Diagnostic>,
) -> Option<T> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => {
            diags.push(Diagnostic::error(
                "BX803",
                rel,
                format!("the file cannot be read: {e}"),
            ));
            return None;
        }
    };
    match toml::from_str(&text) {
        Ok(value) => Some(value),
        Err(e) => {
            let line = e.span().map(|s| line_of_offset(&text, s.start));
            diags.push(Diagnostic::error("BX803", rel, e.message().to_owned()).at_line(line));
            None
        }
    }
}

/// Reads modules from `local/modules/*/install/module.toml`. A module with an error stays
/// in the list disabled: the admin and `check` show what is wrong with it.
pub fn load(root: &Path, config: &Config, diags: &mut Vec<Diagnostic>) -> Vec<Package> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root.join(MODULES))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join(MANIFEST).is_file())
        .collect();
    dirs.sort();
    let mut packages = Vec::new();
    for dir in dirs {
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        packages.extend(inspect(&dir, &name, config, diags));
    }
    check_requires(&mut packages, diags);
    packages
}

/// Reads and validates one module from `dir`; `name` is its folder name in `local/modules/`
/// (it must match the id). A module with an error is returned disabled; without
/// a parsed `install/module.toml`, `None`.
pub fn inspect(
    dir: &Path,
    name: &str,
    config: &Config,
    diags: &mut Vec<Diagnostic>,
) -> Option<Package> {
    let rel = |file: &str| format!("{MODULES}/{name}/{file}");
    let file = read_toml::<ModuleFile>(&dir.join(MANIFEST), &rel(MANIFEST), diags)?;
    // Settings and menu are optional: no file means empty.
    let options = match dir.join(OPTIONS) {
        path if path.is_file() => read_toml::<OptionsFile>(&path, &rel(OPTIONS), diags),
        _ => Some(OptionsFile::default()),
    };
    let menu = match dir.join(MENU) {
        path if path.is_file() => read_toml::<MenuFile>(&path, &rel(MENU), diags),
        _ => Some(MenuFile::default()),
    };
    let parsed = options.is_some() && menu.is_some();
    let manifest = Manifest {
        module: file.module,
        permissions: file.permissions,
        rights: file.rights,
        options: options.map(|o| o.option).unwrap_or_default(),
        menu: menu.map(|m| m.menu).unwrap_or_default(),
    };
    let mut found = problems(&manifest, name, config);
    for problem in &found {
        diags.push(Diagnostic::error("BX804", rel(MANIFEST), problem.clone()));
    }
    let menu_problems = menu::problems(&manifest.menu, &code_prefix(name), name);
    for problem in &menu_problems {
        diags.push(Diagnostic::error("BX804", rel(MENU), problem.clone()));
    }
    found.extend(menu_problems);
    if !dir.join(ENTRY).is_file() {
        found.push(String::new());
        diags.push(Diagnostic::error(
            "BX804",
            rel(MANIFEST),
            format!("no entry point {}", rel(ENTRY)),
        ));
    }
    let disabled = config.modules.disabled.contains(&manifest.module.id);
    let enabled = parsed && found.is_empty() && !disabled;
    Some(Package {
        dir: dir.to_path_buf(),
        manifest,
        enabled,
    })
}

/// Dependencies between modules: if one is missing or the version is wrong, the module is disabled.
fn check_requires(packages: &mut [Package], diags: &mut Vec<Diagnostic>) {
    loop {
        let mut changed = false;
        for i in 0..packages.len() {
            if !packages[i].enabled {
                continue;
            }
            for (dep, req) in packages[i].manifest.module.requires.clone() {
                let found = packages.iter().find(|p| p.id() == dep && p.enabled);
                let ok = found.is_some_and(|p| {
                    let version = semver::Version::parse(&p.manifest.module.version);
                    semver::VersionReq::parse(&req)
                        .is_ok_and(|r| version.is_ok_and(|v| r.matches(&v)))
                });
                if !ok {
                    diags.push(Diagnostic::error(
                        "BX804",
                        packages[i].rel(MANIFEST),
                        format!("enabled module {dep} version {req} is required"),
                    ));
                    packages[i].enabled = false;
                    changed = true;
                    break;
                }
            }
        }
        if !changed {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn ids_and_prefixes() {
        assert!(valid_id("acme.delivery"));
        assert!(valid_id("acme2.calc_v2"));
        assert!(!valid_id("Acme.delivery"));
        assert!(!valid_id("acme"));
        assert!(!valid_id("acme.a.b"));
        assert!(!valid_id("acme.2x"));
        assert_eq!(code_prefix("acme.delivery"), "acme_delivery_");
    }
}
