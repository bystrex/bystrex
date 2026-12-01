//! Menu migration: `kind:"menu"` records, the previous site's `.<type>.menu.php`
//! files, are collected into `menu/<type>.toml`: the `/` folder menu gives the main items,
//! menus of other folders become `[[folder]]` (as in `menu.rs`).
//!
//! Records are untrusted: the type and folder are checked, links with the
//! `javascript:`, `vbscript:` and `data:` schemes are dropped, lengths are limited.
//! An already filled menu file is not overwritten, so edits after the migration are not
//! lost; an empty one (as in a new project) is replaced.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::menu::{self, Menu, MenuFolder, MenuItem, MenuSections, MAX_SECTION_DEPTH};
use crate::migrate_audit::{code, more, MAX_ITEMS};

const MAX_VALUE: usize = 4096;
const MAX_ROWS: usize = 1000;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MenuRecord {
    /// Menu type: `top`, `left`.
    #[serde(rename = "type")]
    pub menu_type: String,
    /// Menu file folder from the site root: `/`, `/about/`.
    pub dir: String,
    #[serde(default)]
    pub items: Vec<MenuItem>,
    /// Infoblock sections after the items (`bitrix:menu.sections` in
    /// `.<type>.menu_ext.php`).
    #[serde(default)]
    pub sections: Option<MenuSections>,
}

/// Menu migration outcome.
#[derive(Debug, Default)]
pub struct Written {
    pub files: Vec<PathBuf>,
    /// Menu types whose files are already filled and left as they are.
    pub kept: Vec<String>,
    /// `MIGRATION.md` checklist lines.
    pub notes: Vec<String>,
    pub errors: Vec<String>,
}

/// A link that must not be put into `href`.
fn unsafe_link(url: &str) -> bool {
    let flat: String = url
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .collect::<String>()
        .to_ascii_lowercase();
    ["javascript:", "vbscript:", "data:"]
        .iter()
        .any(|s| flat.starts_with(s))
}

/// A link from the menu folder, like `Rel2Abs` in Bitrix: a relative one resolves
/// from `dir`, an absolute one or one with a scheme stays as is.
fn absolute(dir: &str, url: &str) -> String {
    let url = url.trim();
    let scheme = url
        .split_once(':')
        .is_some_and(|(s, _)| !s.is_empty() && !s.contains(['/', '?', '#']));
    if url.is_empty() || url.starts_with(['/', '#']) || scheme {
        url.to_owned()
    } else {
        format!("{dir}{}", url.trim_start_matches("./"))
    }
}

/// An item from a record; `None` means the item was dropped (the reason is in `notes`).
fn clean(dir: &str, item: MenuItem, notes: &mut Vec<String>, at: &str) -> Option<MenuItem> {
    let title = item.title.split_whitespace().collect::<Vec<_>>().join(" ");
    let url = absolute(dir, &item.url);
    if unsafe_link(&url) {
        notes.push(format!(
            "- [ ] {at}: item {} with a script link not migrated",
            code(&title)
        ));
        return None;
    }
    let too_long = title.len() > MAX_VALUE
        || url.len() > MAX_VALUE
        || item.params.len() > 100
        || item.additional.len() > 100
        || item
            .params
            .iter()
            .any(|(k, v)| k.len() > 200 || v.len() > MAX_VALUE)
        || item.additional.iter().any(|a| a.len() > MAX_VALUE)
        || item.condition.as_ref().is_some_and(|c| c.len() > MAX_VALUE);
    if too_long {
        notes.push(format!(
            "- [ ] {at}: item {} is too long, not migrated",
            code(&title)
        ));
        return None;
    }
    if let Some(condition) = &item.condition {
        notes.push(format!(
            "- [ ] {at}: item {} was shown when {} — hidden until the condition is ported",
            code(&title),
            code(condition)
        ));
    }
    let additional = item
        .additional
        .iter()
        .map(|a| absolute(dir, a))
        .filter(|a| !a.is_empty() && !unsafe_link(a))
        .collect();
    Some(MenuItem {
        title,
        url,
        additional,
        params: item.params,
        condition: item.condition.filter(|c| !c.trim().is_empty()),
        // Bitrix menu files are flat: nesting comes from `CHILD_MENU_TYPE`.
        children: Vec::new(),
    })
}

/// Collects the menu from records and writes `menu/<type>.toml`.
pub fn write(root: &Path, records: Vec<MenuRecord>) -> Written {
    let mut out = Written::default();
    let mut menus: BTreeMap<String, Menu> = BTreeMap::new();
    for record in records {
        if !menu::is_name(&record.menu_type) {
            out.errors.push(format!(
                "menu {}: invalid type",
                record.menu_type.escape_debug()
            ));
            continue;
        }
        if !menu::is_folder(&record.dir) {
            out.errors.push(format!(
                "menu {} in {}: invalid folder",
                record.menu_type,
                record.dir.escape_debug()
            ));
            continue;
        }
        let at = code(&format!("{}{}", record.dir, record.menu_type));
        let items: Vec<MenuItem> = record
            .items
            .into_iter()
            .take(MAX_ROWS)
            .filter_map(|item| clean(&record.dir, item, &mut out.notes, &at))
            .collect();
        let sections = match record.sections {
            Some(s) if crate::schema::is_code(&s.iblock) => Some(MenuSections {
                depth: s.depth.clamp(1, MAX_SECTION_DEPTH),
                ..s
            }),
            Some(s) => {
                out.errors.push(format!(
                    "menu {at}: invalid infoblock code {}",
                    s.iblock.escape_debug()
                ));
                None
            }
            None => None,
        };
        let menu = menus.entry(record.menu_type).or_default();
        if record.dir == "/" {
            menu.items = items;
            menu.sections = sections;
        } else {
            menu.folders.retain(|f| f.path != record.dir);
            menu.folders.push(MenuFolder {
                path: record.dir,
                sections,
                items,
            });
        }
    }
    for (name, mut menu) in menus {
        menu.folders.sort_by(|a, b| a.path.cmp(&b.path));
        let path = root.join(menu::DIR).join(format!("{name}.toml"));
        if filled(&path) {
            out.kept.push(name);
            continue;
        }
        let saved = menu.to_toml().map_err(|e| e.to_string()).and_then(|text| {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&path, text).map_err(|e| e.to_string())
        });
        match saved {
            Ok(()) => out.files.push(path),
            Err(e) => out.errors.push(format!("menu {name}: {e}")),
        }
    }
    out
}

/// The menu file exists and has items (or cannot be read, so it is left alone).
fn filled(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Err(_) => false,
        Ok(meta) if !meta.is_file() => true,
        Ok(_) => match std::fs::read_to_string(path).map(|t| Menu::parse(&t)) {
            Ok(Ok(menu)) => {
                !menu.items.is_empty() || !menu.folders.is_empty() || menu.sections.is_some()
            }
            _ => true,
        },
    }
}

/// The `MIGRATION.md` section about menus.
pub fn checklist(written: &Written) -> Option<String> {
    if written.notes.is_empty() && written.kept.is_empty() {
        return None;
    }
    let mut out = String::from("## Menus\n\n");
    for name in &written.kept {
        let _ = writeln!(
            out,
            "- [ ] {} was already filled in and left as is: the old site's menu is not written",
            code(&format!("{}/{name}.toml", menu::DIR))
        );
    }
    for note in written.notes.iter().take(MAX_ITEMS) {
        out.push_str(note);
        out.push('\n');
    }
    more(&mut out, written.notes.len());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_made_absolute() {
        assert_eq!(absolute("/about/", "history/"), "/about/history/");
        assert_eq!(absolute("/about/", "./team.php"), "/about/team.php");
        assert_eq!(absolute("/about/", "/news/"), "/news/");
        assert_eq!(absolute("/about/", "https://x.ru/"), "https://x.ru/");
        assert_eq!(absolute("/about/", "mailto:a@b.ru"), "mailto:a@b.ru");
        assert_eq!(absolute("/about/", "?tab=1"), "/about/?tab=1");
        assert!(unsafe_link(" JavaScript:alert(1)"));
        assert!(unsafe_link("java\tscript:alert(1)"));
        assert!(!unsafe_link("/javascript/"));
    }
}
