//! Third-party modules in the admin: module permission,
//! menu items from `admin/menu.toml`, finding a module by page address.

use bystrex_core::package::{page_of, MenuEntry, Package};
use bystrex_db::{groups, Db};
use bystrex_web::site::Site;

use crate::auth::Viewer;
use crate::error::AdminError;
use crate::menu::Item;
use crate::urls;

/// The user's module permission: the one given to groups, but not lower than the default
/// from `install/module.toml`; administrators get full access.
pub async fn letter(db: &Db, viewer: &Viewer, package: &Package) -> Result<char, AdminError> {
    let set = groups::module_letter(db, &viewer.groups, package.id()).await?;
    Ok(set.max(package.default_letter()))
}

/// The enabled module that owns page `<vendor>_<module>_<page>.php`.
pub fn by_page<'a>(site: &'a Site, file: &'a str) -> Option<(&'a Package, &'a str)> {
    site.project
        .packages
        .iter()
        .filter(|p| p.enabled)
        .find_map(|p| page_of(file, &p.code_prefix()).map(|page| (p, page)))
}

/// An enabled module by id.
pub fn by_id<'a>(site: &'a Site, id: &str) -> Option<&'a Package> {
    site.project
        .packages
        .iter()
        .find(|p| p.enabled && p.id() == id)
}

/// Module settings address.
pub fn settings_url(id: &str) -> String {
    format!(
        "{}?mid={}&lang=ru",
        urls::page("settings.php"),
        urls::enc(id)
    )
}

fn item(entry: &MenuEntry, letter: char) -> Option<Item> {
    let right = entry.right.chars().next().unwrap_or('R');
    if letter < right {
        return None;
    }
    let items: Vec<Item> = entry.items.iter().filter_map(|e| item(e, letter)).collect();
    let url = entry.url.as_ref().map(|u| {
        if u.starts_with('/') {
            u.clone()
        } else {
            urls::page(u)
        }
    });
    if url.is_none() && items.is_empty() {
        return None;
    }
    Some(Item {
        title: entry.text.clone(),
        sort: entry.sort,
        url,
        items,
    })
}

/// Module menu items: section (`content`, `shop`, ...) → item.
pub async fn menu_items(
    db: &Db,
    site: &Site,
    viewer: &Viewer,
) -> Result<Vec<(&'static str, Item)>, AdminError> {
    let mut out = Vec::new();
    for package in site.project.packages.iter().filter(|p| p.enabled) {
        let letter = letter(db, viewer, package).await?;
        if letter <= groups::DENY {
            continue;
        }
        for entry in &package.manifest.menu {
            if let (Some(section), Some(item)) = (entry.section(), item(entry, letter)) {
                out.push((section, item));
            }
        }
    }
    Ok(out)
}

/// Whether the user has permission on at least one module.
pub async fn any_access(db: &Db, site: &Site, viewer: &Viewer) -> Result<bool, AdminError> {
    for package in site.project.packages.iter().filter(|p| p.enabled) {
        if letter(db, viewer, package).await? > groups::DENY {
            return Ok(true);
        }
    }
    Ok(false)
}
