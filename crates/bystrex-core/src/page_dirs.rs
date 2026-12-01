//! Static page sections, Bitrix `.section.php`:
//! `pages/<folder>/_section.toml` sets the section name for breadcrumbs and
//! properties inherited by pages of this folder and nested ones.
//!
//! ```toml
//! name = "About us"
//!
//! [properties]
//! description = "Who we are and what we do"
//! keywords = "company, history"
//! ```
//!
//! Property names are case-insensitive, as in Bitrix: stored in lowercase.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::diag::Diagnostic;
use crate::error::CoreError;
use crate::project::{list_files, rel, toml_diag};

/// Section file name in a `pages/` folder.
pub const FILE: &str = "_section.toml";
const MAX_NAME: usize = 64;
const MAX_VALUE: usize = 4096;

/// A section: the name for breadcrumbs and folder properties.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, String>,
}

/// Sections by folder address: `/`, `/about/`.
pub type Sections = BTreeMap<String, Section>;

/// Property name in lowercase: Latin letters, digits, `_`. `None` means invalid.
pub fn property_name(name: &str) -> Option<String> {
    let ok = !name.is_empty()
        && name.len() <= MAX_NAME
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    ok.then(|| name.to_ascii_lowercase())
}

/// Checks and normalizes properties: names in lowercase, values on one line.
pub fn normalize(props: BTreeMap<String, String>) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for (key, value) in props {
        let name = property_name(&key)
            .ok_or_else(|| format!("property name {key:?}: Latin letters, digits and _"))?;
        if value.len() > MAX_VALUE {
            return Err(format!("property {name}: longer than {MAX_VALUE} bytes"));
        }
        if out
            .insert(name.clone(), value.replace(['\r', '\n'], " "))
            .is_some()
        {
            return Err(format!("property {name} is specified twice"));
        }
    }
    Ok(out)
}

/// Parses `_section.toml`.
pub fn parse(text: &str) -> Result<Section, String> {
    let section: Section = toml::from_str(text).map_err(|e| e.message().to_owned())?;
    Ok(Section {
        name: section.name.filter(|n| !n.trim().is_empty()),
        properties: normalize(section.properties)?,
    })
}

/// `_section.toml` text.
pub fn compose(section: &Section) -> Result<String, toml::ser::Error> {
    toml::to_string(section)
}

/// Sections of project `root` from `pages/**/_section.toml`.
pub(crate) fn load(root: &Path, diags: &mut Vec<Diagnostic>) -> Sections {
    let dir = root.join("pages");
    let mut out = Sections::new();
    for path in list_files(&dir, &["toml"]) {
        if path.file_name().and_then(|n| n.to_str()) != Some(FILE) {
            continue;
        }
        let file = rel(&path, root);
        let folder = path.parent().map(|p| rel(p, &dir)).unwrap_or_default();
        let url = if folder.is_empty() {
            "/".to_owned()
        } else {
            format!("/{folder}/")
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => {
                diags.push(Diagnostic::error(
                    "BX403",
                    file,
                    format!("the file cannot be read: {e}"),
                ));
                continue;
            }
        };
        match toml::from_str::<Section>(&text) {
            Err(e) => diags.push(toml_diag("BX403", &file, &text, &e)),
            Ok(_) => match parse(&text) {
                Ok(section) => {
                    out.insert(url, section);
                }
                Err(e) => diags.push(Diagnostic::error("BX403", file, e)),
            },
        }
    }
    out
}

/// A previous site folder from `.section.php`.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct FolderRecord {
    /// Folder address: `/`, `/about/`.
    pub path: String,
    /// `$sSectionName`.
    #[serde(default)]
    pub name: Option<String>,
    /// `$arDirProperties`.
    #[serde(default)]
    pub properties: BTreeMap<String, String>,
}

/// Folder address → path in `pages/`: `/` → ``, `/about/team/` → `about/team`.
fn folder_dir(path: &str) -> Option<String> {
    if path == "/" {
        return Some(String::new());
    }
    let inner = path.strip_prefix('/')?.strip_suffix('/')?;
    let ok = inner.len() <= 512
        && inner.split('/').all(|s| {
            !s.is_empty()
                && !s.starts_with('.')
                && s.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
        });
    ok.then(|| inner.to_owned())
}

/// Writes `_section.toml` from the import. An existing file is left alone
/// (`Ok(None)`): someone may have started editing it.
pub fn write(root: &Path, folder: &FolderRecord) -> Result<Option<PathBuf>, CoreError> {
    let invalid =
        |why: &str| CoreError::Migrate(format!("folder {}: {why}", folder.path.escape_debug()));
    let dir = folder_dir(&folder.path).ok_or_else(|| invalid("invalid address"))?;
    let name = folder
        .name
        .as_deref()
        .map(|n| n.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|n| !n.is_empty());
    if name.as_ref().is_some_and(|n| n.len() > MAX_VALUE) {
        return Err(invalid("name longer than 4096 bytes"));
    }
    let section = Section {
        name,
        properties: normalize(folder.properties.clone()).map_err(|e| invalid(&e))?,
    };
    let text = compose(&section).map_err(|e| invalid(&e.to_string()))?;
    let mut target = root.join("pages");
    if !dir.is_empty() {
        target.push(&dir);
    }
    target.push(FILE);
    if std::fs::symlink_metadata(&target).is_ok() {
        return Ok(None);
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| invalid(&e.to_string()))?;
    }
    std::fs::write(&target, text).map_err(|e| invalid(&e.to_string()))?;
    Ok(Some(target))
}

/// Address folders from the root: `/a/b/` → `/`, `/a/`, `/a/b/`.
pub fn folders(url: &str) -> Vec<String> {
    let mut out = vec!["/".to_owned()];
    let mut current = String::from("/");
    for part in url.split('/').filter(|p| !p.is_empty()) {
        current.push_str(part);
        current.push('/');
        out.push(current.clone());
    }
    out
}

/// Properties of the address folders: the nearest folder wins.
pub fn dir_properties(sections: &Sections, url: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for folder in folders(url) {
        if let Some(section) = sections.get(&folder) {
            out.extend(section.properties.clone());
        }
    }
    out
}

/// Section names along the path to the address: (name, folder address) from the root.
pub fn chain(sections: &Sections, url: &str) -> Vec<(String, String)> {
    folders(url)
        .into_iter()
        .filter_map(|folder| {
            let name = sections.get(&folder)?.name.clone()?;
            Some((name, folder))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(name: Option<&str>, props: &[(&str, &str)]) -> Section {
        Section {
            name: name.map(str::to_owned),
            properties: props
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        }
    }

    #[test]
    fn inherits_from_nearest_folder() {
        let mut sections = Sections::new();
        sections.insert(
            "/".into(),
            section(
                Some("Home"),
                &[("keywords", "common"), ("robots", "index, follow")],
            ),
        );
        sections.insert(
            "/about/".into(),
            section(Some("About the company"), &[("keywords", "about us")]),
        );
        sections.insert("/about/team/".into(), section(None, &[("tag", "x")]));
        let props = dir_properties(&sections, "/about/team/");
        assert_eq!(props.get("keywords").map(String::as_str), Some("about us"));
        assert_eq!(
            props.get("robots").map(String::as_str),
            Some("index, follow")
        );
        assert_eq!(props.get("tag").map(String::as_str), Some("x"));
        assert_eq!(
            chain(&sections, "/about/team/"),
            [
                ("Home".to_owned(), "/".to_owned()),
                ("About the company".to_owned(), "/about/".to_owned())
            ]
        );
        assert_eq!(folders("/"), ["/"]);
    }

    #[test]
    fn parse_normalizes_and_refuses_bad_names() {
        let ok = parse(
            "name = \"Section\"\n[properties]\nKEYWORDS = \"a\\nb\"\nNOT_SHOW_NAV_CHAIN = \"Y\"\n",
        )
        .unwrap_or_default();
        assert_eq!(
            ok.properties.get("keywords").map(String::as_str),
            Some("a b")
        );
        assert_eq!(
            ok.properties.get("not_show_nav_chain").map(String::as_str),
            Some("Y")
        );
        assert!(parse("[properties]\n\"a b\" = \"x\"\n").is_err());
        assert!(parse("[properties]\nkey = \"x\"\nKEY = \"y\"\n").is_err());
        assert!(parse("name = \"x\"\nevil = 1\n").is_err());
        assert!(parse(&format!(
            "[properties]\nk = \"{}\"\n",
            "x".repeat(MAX_VALUE + 1)
        ))
        .is_err());
    }

    #[test]
    fn folder_paths_stay_in_pages() {
        assert_eq!(folder_dir("/").as_deref(), Some(""));
        assert_eq!(folder_dir("/a/b/").as_deref(), Some("a/b"));
        assert_eq!(folder_dir("/о-нас/").as_deref(), Some("о-нас"));
        for bad in [
            "", "/a", "a/", "//", "/../", "/a/../b/", "/.git/", "/a//b/", "/a\\b/", "/a b/",
            "/a\0/",
        ] {
            assert_eq!(folder_dir(bad), None, "{bad:?}");
        }
    }
}
