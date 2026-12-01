//! Site menu: `menu/top.toml`. `[[item]]` entries are the site folder menu,
//! `[[folder]]` are menus of nested folders, like `.<type>.menu.php` files in
//! Bitrix folders: a page gets the menu of the nearest folder up its address.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Menu {
    /// Infoblock sections after the site folder menu items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sections: Option<MenuSections>,
    #[serde(default, rename = "item")]
    pub items: Vec<MenuItem>,
    /// Menus of nested folders.
    #[serde(default, rename = "folder", skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<MenuFolder>,
}

/// A folder menu: the path from the site root with `/` at both ends, and its items.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MenuFolder {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sections: Option<MenuSections>,
    #[serde(default, rename = "item")]
    pub items: Vec<MenuItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MenuItem {
    pub title: String,
    pub url: String,
    /// Addresses where the item is also highlighted (`ADDITIONAL_LINKS`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional: Vec<String>,
    /// Item parameters for the template (`PARAMS`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, String>,
    /// Display condition from the previous site, as PHP text. Not executed: an item
    /// with a condition is hidden until the condition is migrated (a checklist item).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<MenuItem>,
}

/// Infoblock sections in the menu, like `bitrix:menu.sections` in `.menu_ext.php`:
/// active sections down to `depth` follow the folder menu items.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MenuSections {
    /// Infoblock code.
    pub iblock: String,
    #[serde(default = "one")]
    pub depth: usize,
}

fn one() -> usize {
    1
}

/// Section depth in the menu: from 1 to 10.
pub const MAX_SECTION_DEPTH: usize = 10;

/// Menu of one folder: the file's items and infoblock sections after them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level<'a> {
    pub items: &'a [MenuItem],
    pub sections: Option<&'a MenuSections>,
}

/// Menu file from the project root: `menu/<name>.toml`.
pub const DIR: &str = "menu";

/// Address folder: `/about/team/` → itself, `/about/page.php` → `/about/`.
pub fn dir_of(path: &str) -> &str {
    match path.rfind('/') {
        Some(i) => &path[..=i],
        None => "/",
    }
}

impl Menu {
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// Menu file text with an explanation at the top.
    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        Ok(format!(
            "# Site menu. Edit the file by hand or in the admin:\n\
             # Content → Site structure → Files and folders.\n\n{}",
            toml::to_string(self)?
        ))
    }

    fn root(&self) -> Level<'_> {
        Level {
            items: &self.items,
            sections: self.sections.as_ref(),
        }
    }

    /// Menu for page `path`: the nearest folder up the address, but not above
    /// the site folder; otherwise the site folder menu.
    pub fn for_page(&self, path: &str) -> Level<'_> {
        let dir = dir_of(path);
        self.folders
            .iter()
            .filter(|f| dir.starts_with(f.path.as_str()))
            .max_by_key(|f| f.path.len())
            .map_or_else(|| self.root(), MenuFolder::level)
    }

    /// Menu of exactly this folder (the `CHILD_MENU_TYPE` child level): for the site
    /// folder, the main items.
    pub fn in_dir(&self, dir: &str, site_dir: &str) -> Option<Level<'_>> {
        if dir == site_dir {
            return Some(self.root());
        }
        self.folders
            .iter()
            .find(|f| f.path == dir)
            .map(MenuFolder::level)
    }

    /// Folder menu for editing; if there is none, `None`.
    pub fn folder_mut(&mut self, path: &str) -> Option<&mut Vec<MenuItem>> {
        self.folders
            .iter_mut()
            .find(|f| f.path == path)
            .map(|f| &mut f.items)
    }
}

impl MenuFolder {
    fn level(&self) -> Level<'_> {
        Level {
            items: &self.items,
            sections: self.sections.as_ref(),
        }
    }
}

/// Menu folder path: starts and ends with `/`, without `..`, `//`, `\` and
/// control characters.
pub fn is_folder(path: &str) -> bool {
    path.starts_with('/')
        && path.ends_with('/')
        && path.len() <= 512
        && !path.contains("//")
        && !path.contains('\\')
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| part != "." && part != "..")
}

/// Menu name: ASCII letters, digits, `_` and `-`.
pub fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = r#"
[[item]]
title = "About the company"
url = "/about/"
additional = ["/company/"]
params = { icon = "info" }

[[item]]
title = "Account"
url = "/personal/"
condition = "$USER->IsAuthorized()"

[[folder]]
path = "/about/"
sections = { iblock = "news", depth = 2 }

[[folder.item]]
title = "History"
url = "/about/history/"

[[folder]]
path = "/about/team/"
"#;

    #[test]
    fn page_gets_nearest_folder_menu() {
        let menu = Menu::parse(TEXT).unwrap();
        assert_eq!(menu.items[0].additional, ["/company/"]);
        assert_eq!(menu.items[0].params["icon"], "info");
        assert_eq!(
            menu.items[1].condition.as_deref(),
            Some("$USER->IsAuthorized()")
        );
        assert_eq!(menu.for_page("/").items[0].title, "About the company");
        assert_eq!(
            menu.for_page("/news/x/").items[0].title,
            "About the company"
        );
        assert_eq!(menu.for_page("/about/").items[0].title, "History");
        assert_eq!(menu.for_page("/about/history/").items[0].title, "History");
        assert_eq!(menu.for_page("/about/index.php").items[0].title, "History");
        // An empty file in a folder is an empty menu, not the menu above.
        assert!(menu.for_page("/about/team/lead/").items.is_empty());
        let about = menu.in_dir("/about/", "/").unwrap();
        assert_eq!(about.items[0].title, "History");
        assert_eq!(about.sections.unwrap().depth, 2);
        assert!(menu.for_page("/").sections.is_none());
        assert_eq!(menu.in_dir("/", "/").unwrap().items.len(), 2);
        assert!(menu.in_dir("/news/", "/").is_none());

        // Writing and reading lose no folders or item fields.
        let again = Menu::parse(&menu.to_toml().unwrap()).unwrap();
        assert_eq!(again, menu);
    }

    #[test]
    fn folder_paths_are_checked() {
        assert!(is_folder("/about/"));
        assert!(is_folder("/"));
        for bad in ["about/", "/about", "/a/../b/", "/a//b/", "/a\\b/", "/a/./"] {
            assert!(!is_folder(bad), "{bad}");
        }
    }
}
