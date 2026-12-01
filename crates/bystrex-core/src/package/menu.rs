//! A module's `admin/menu.toml`: like the item array from Bitrix `admin/menu.php`.

use serde::{Deserialize, Serialize};

/// Sections of the admin main menu: Bitrix identifier → Bystrex section.
pub const GLOBAL_MENUS: &[(&str, &str)] = &[
    ("global_menu_desktop", "desktop"),
    ("global_menu_content", "content"),
    ("global_menu_landing", "sites"),
    ("global_menu_marketing", "marketing"),
    ("global_menu_store", "shop"),
    ("global_menu_services", "services"),
    ("global_menu_statistics", "analytics"),
    ("global_menu_settings", "settings"),
];

/// Menu item: `parent_menu`, `sort`, `text`, `title`, `url`, `items`, as in Bitrix.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MenuEntry {
    /// Main menu section (`global_menu_store`); not needed for nested items.
    #[serde(default)]
    pub parent_menu: Option<String>,
    #[serde(default = "default_sort")]
    pub sort: u32,
    pub text: String,
    #[serde(default)]
    pub title: Option<String>,
    /// Module page `<vendor>_<module>_<page>.php` or `settings.php?mid=<id>`.
    #[serde(default)]
    pub url: Option<String>,
    /// Module permission letter from which the item is visible.
    #[serde(default = "default_right")]
    pub right: String,
    #[serde(default)]
    pub items: Vec<MenuEntry>,
}

fn default_sort() -> u32 {
    500
}

fn default_right() -> String {
    "R".to_owned()
}

impl MenuEntry {
    /// Bystrex section by `parent_menu`.
    pub fn section(&self) -> Option<&'static str> {
        let id = self.parent_menu.as_deref()?;
        GLOBAL_MENUS.iter().find(|(g, _)| *g == id).map(|(_, s)| *s)
    }
}

/// Module page name from the address: `acme_delivery_shipments.php` → `shipments`.
pub fn page_of<'a>(url: &'a str, prefix: &str) -> Option<&'a str> {
    let url = url.strip_prefix("/bitrix/admin/").unwrap_or(url);
    let name = url.strip_prefix(prefix)?.strip_suffix(".php")?;
    let ok = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    ok.then_some(name)
}

/// Module menu errors: section, page address, permission letter.
pub fn problems(entries: &[MenuEntry], prefix: &str, id: &str) -> Vec<String> {
    let mut out = Vec::new();
    check(entries, prefix, id, true, &mut out);
    out
}

fn check(entries: &[MenuEntry], prefix: &str, id: &str, top: bool, out: &mut Vec<String>) {
    for entry in entries {
        match (&entry.parent_menu, top) {
            (None, true) => out.push(format!(
                "item \"{}\": no parent_menu; possible: {}",
                entry.text,
                ids()
            )),
            (Some(_), _) if entry.section().is_none() => out.push(format!(
                "item \"{}\": parent_menu = \"{}\" does not exist; possible: {}",
                entry.text,
                entry.parent_menu.as_deref().unwrap_or_default(),
                ids()
            )),
            _ => {}
        }
        if let Some(url) = &entry.url {
            let settings =
                url.trim_start_matches("/bitrix/admin/") == format!("settings.php?mid={id}");
            if page_of(url, prefix).is_none() && !settings {
                out.push(format!(
                    "item \"{}\": url = \"{url}\" — expected {prefix}<page>.php or settings.php?mid={id}",
                    entry.text
                ));
            }
        }
        let letter = &entry.right;
        if letter.len() != 1 || !letter.chars().all(|c| c.is_ascii_uppercase()) {
            out.push(format!(
                "item \"{}\": right = \"{letter}\" — expected a letter A–Z",
                entry.text
            ));
        }
        check(&entry.items, prefix, id, false, out);
    }
}

fn ids() -> String {
    GLOBAL_MENUS
        .iter()
        .map(|(g, _)| *g)
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn menu_problems() {
        let text = r#"
[[menu]]
parent_menu = "global_menu_store"
text = "Shipments"
url = "acme_hello_shipments.php"

[[menu.items]]
text = "Settings"
url = "settings.php?mid=acme.hello"

[[menu]]
parent_menu = "global_menu_clients"
text = "Foreign"
url = "other_page.php"
right = "rw"
"#;
        let file: super::super::MenuFile = toml::from_str(text).unwrap();
        assert_eq!(file.menu[0].section(), Some("shop"));
        let found = problems(&file.menu, "acme_hello_", "acme.hello").join("\n");
        assert!(!found.contains("Shipments"), "{found}");
        assert!(!found.contains("Settings"), "{found}");
        assert!(
            found.contains("global_menu_clients\" does not exist"),
            "{found}"
        );
        assert!(found.contains("expected acme_hello_<page>.php"), "{found}");
        assert!(found.contains("right = \"rw\""), "{found}");
        assert_eq!(
            page_of("/bitrix/admin/acme_hello_list.php", "acme_hello_"),
            Some("list")
        );
    }
}
