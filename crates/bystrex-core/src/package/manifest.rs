//! Module description files: `install/module.toml`, `options.toml`, `admin/menu.toml`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::menu::MenuEntry;
use super::{valid_id, API_VERSION, OPTIONS};
use crate::config::Config;
use crate::layout::MODULES;

/// `install/module.toml`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ModuleFile {
    pub module: ModuleInfo,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub rights: Option<Rights>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ModuleInfo {
    pub id: String,
    /// `MODULE_NAME`.
    pub name: String,
    /// `MODULE_DESCRIPTION`.
    #[serde(default)]
    pub description: String,
    /// `MODULE_VERSION`, semver.
    pub version: String,
    /// `MODULE_VERSION_DATE`.
    #[serde(default)]
    pub version_date: String,
    /// `PARTNER_NAME`.
    #[serde(default)]
    pub partner_name: String,
    /// `PARTNER_URI`.
    #[serde(default)]
    pub partner_uri: String,
    #[serde(default)]
    pub license: String,
    /// Core version requirement, for example `>=1.0, <2.0`.
    pub bystrex: String,
    /// Core modules without which the module does not load (`catalog`, `shop`).
    #[serde(default)]
    pub modules: Vec<String>,
    /// Other modules: id → version requirement.
    #[serde(default)]
    pub requires: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    /// Hosts for `bystrex.http.fetch`.
    #[serde(default)]
    pub http: Vec<String>,
    /// Site infoblocks; the module's own infoblocks are always available.
    #[serde(default)]
    pub iblocks: IblockAccess,
    /// `bystrex.mail.send`.
    #[serde(default)]
    pub mail: bool,
    /// Module runtime memory, MB.
    #[serde(default)]
    pub memory_mb: Option<u32>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct IblockAccess {
    #[serde(default)]
    pub read: Vec<String>,
    #[serde(default)]
    pub write: Vec<String>,
}

/// Module access levels, like `GetModuleRightList()`: `[letter, label]` in ascending order.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Rights {
    pub levels: Vec<(String, String)>,
    #[serde(default = "default_letter")]
    pub default: String,
}

fn default_letter() -> String {
    "D".to_owned()
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum OptionType {
    #[default]
    String,
    Text,
    Number,
    Bool,
    Enum,
}

/// `options.toml`.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OptionsFile {
    #[serde(default)]
    pub option: Vec<OptionDef>,
}

/// A field of the "Module settings" form.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OptionDef {
    pub code: String,
    pub name: String,
    #[serde(default, rename = "type")]
    pub kind: OptionType,
    /// Options for `enum`.
    #[serde(default)]
    pub values: Vec<String>,
    /// Like `default_option.php`.
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub required: bool,
    /// Stored in `data/secrets/`, not shown after saving.
    #[serde(default)]
    pub secret: bool,
    #[serde(default)]
    pub hint: Option<String>,
}

/// `admin/menu.toml`.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MenuFile {
    #[serde(default)]
    pub menu: Vec<MenuEntry>,
}

/// Everything the module declared about itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub module: ModuleInfo,
    pub permissions: Permissions,
    pub rights: Option<Rights>,
    pub options: Vec<OptionDef>,
    pub menu: Vec<MenuEntry>,
}

fn version_problems(info: &ModuleInfo) -> Vec<String> {
    let mut out = Vec::new();
    if semver::Version::parse(&info.version).is_err() {
        out.push(format!(
            "module.version = \"{}\" — expected a version like 1.2.0",
            info.version
        ));
    }
    match semver::VersionReq::parse(&info.bystrex) {
        Err(_) => out.push(format!(
            "module.bystrex = \"{}\" — expected a requirement like \">=1.0, <2.0\"",
            info.bystrex
        )),
        Ok(req) => {
            let core = semver::Version::parse(API_VERSION);
            if core.is_ok_and(|v| !req.matches(&v)) {
                out.push(format!(
                    "the module requires core {}, installed {API_VERSION}",
                    info.bystrex
                ));
            }
        }
    }
    out
}

/// Errors in `install/module.toml` and `options.toml`, except dependencies on other modules.
pub fn problems(manifest: &Manifest, dir_name: &str, config: &Config) -> Vec<String> {
    let info = &manifest.module;
    let mut out = Vec::new();
    if !valid_id(&info.id) {
        out.push(format!(
            "module.id = \"{}\" — expected <vendor>.<module>: lowercase Latin letters, digits, \"_\"",
            info.id
        ));
    }
    if info.id != dir_name {
        out.push(format!(
            "module.id = \"{}\" does not match the folder {MODULES}/{dir_name}/",
            info.id
        ));
    }
    if info.name.trim().is_empty() {
        out.push("module.name is empty".to_owned());
    }
    out.extend(version_problems(info));
    for module in &info.modules {
        let on = match module.as_str() {
            "catalog" => config.modules.catalog,
            "shop" => config.modules.shop,
            _ => {
                out.push(format!(
                    "module.modules: core module \"{module}\" does not exist"
                ));
                continue;
            }
        };
        if !on {
            out.push(format!(
                "core module \"{module}\" is required: enable it in [modules] of bystrex.toml"
            ));
        }
    }
    if let Some(rights) = &manifest.rights {
        let letters: Vec<&str> = rights.levels.iter().map(|(l, _)| l.as_str()).collect();
        let single = |l: &str| l.len() == 1 && l.chars().all(|c| c.is_ascii_uppercase());
        if letters.iter().any(|l| !single(l)) || !letters.windows(2).all(|w| w[0] < w[1]) {
            out.push("rights.levels: letters A–Z in ascending order".to_owned());
        }
        if !letters.contains(&rights.default.as_str()) {
            out.push(format!(
                "rights.default = \"{}\" is not in rights.levels",
                rights.default
            ));
        }
    }
    let mut codes = Vec::new();
    for o in &manifest.options {
        if codes.contains(&&o.code) {
            out.push(format!("{OPTIONS}: code \"{}\" is repeated", o.code));
        }
        codes.push(&o.code);
        if o.kind == OptionType::Enum && o.values.is_empty() {
            out.push(format!("{OPTIONS}: list \"{}\" has no values", o.code));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn manifest_problems() {
        let text = r#"
[module]
id = "acme.hello"
name = "Hello"
version = "1.0"
bystrex = ">=99.0"
modules = ["shop", "nope"]

[rights]
levels = [["R", "Read"], ["D", "None"]]
default = "W"
"#;
        let file: ModuleFile = toml::from_str(text).unwrap();
        let manifest = Manifest {
            module: file.module,
            permissions: file.permissions,
            rights: file.rights,
            options: Vec::new(),
            menu: Vec::new(),
        };
        let found = problems(&manifest, "acme.hello", &Config::default());
        let joined = found.join("\n");
        for part in [
            "module.version",
            "requires core",
            "core module \"shop\"",
            "core module \"nope\" does not exist",
            "ascending",
            "rights.default",
        ] {
            assert!(joined.contains(part), "{part}: {joined}");
        }
    }
}
