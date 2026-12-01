//! Site menu in the admin: the `menu/<name>.toml` file. Items are a table with a nesting
//! level: a level 2 item becomes a subitem of the nearest level 1 item above.
//! With `path=/folder/` the menu of that folder is edited (`[[folder]]` in the same file),
//! like `.<type>.menu.php` in a Bitrix folder. Menus of other folders and item fields
//! not in the table (additional links, parameters, condition) are not lost
//! on save.

use axum::response::Response;
use bystrex_core::menu::{self, MenuFolder, MenuItem};
use bystrex_db::groups;

use super::schema_files as sf;
use super::structure::{self, menu_edit_url, structure_url, MODULE};
use super::Page;
use crate::error::AdminError;
use crate::params::Params;
use crate::see_other;
use crate::urls::enc;
use crate::view::{Choice, Field, FormView, Grid, Link, Tab};

const NEW_ROWS: usize = 3;
const MAX_LEVEL: usize = 4;

/// Folder menu edit address.
pub(crate) fn folder_menu_url(name: &str, path: &str) -> String {
    format!("{}&path={}", menu_edit_url(Some(name)), enc(path))
}

/// Carries fields of previous items with the same name and link over to the new items.
fn keep_extras(items: &mut [MenuItem], old: &[MenuItem]) {
    fn find<'a>(old: &'a [MenuItem], title: &str, url: &str) -> Option<&'a MenuItem> {
        old.iter().find_map(|o| {
            if o.title == title && o.url == url {
                Some(o)
            } else {
                find(&o.children, title, url)
            }
        })
    }
    for item in items {
        if let Some(o) = find(old, &item.title, &item.url) {
            item.additional.clone_from(&o.additional);
            item.params.clone_from(&o.params);
            item.condition.clone_from(&o.condition);
        }
        keep_extras(&mut item.children, old);
    }
}

/// Items in order with their level, starting from one.
fn flatten(items: &[MenuItem], level: usize, out: &mut Vec<(usize, String, String)>) {
    for item in items {
        out.push((level, item.title.clone(), item.url.clone()));
        flatten(&item.children, level + 1, out);
    }
}

/// A tree from a flat list; the level cannot jump by more than one.
fn build(rows: &[(usize, String, String)]) -> Vec<MenuItem> {
    fn insert(items: &mut Vec<MenuItem>, depth: usize, item: MenuItem) {
        match items.last_mut() {
            Some(last) if depth > 1 => insert(&mut last.children, depth - 1, item),
            _ => items.push(item),
        }
    }
    let mut out = Vec::new();
    let mut prev = 0;
    for (level, title, url) in rows {
        let level = (*level).clamp(1, prev + 1);
        prev = level;
        let item = MenuItem {
            title: title.clone(),
            url: url.clone(),
            ..MenuItem::default()
        };
        insert(&mut out, level, item);
    }
    out
}

fn rows_from(form: &Params) -> (Vec<(usize, String, String)>, Vec<String>) {
    let count = form
        .int("M_COUNT")
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0)
        .min(1000);
    let mut rows = Vec::new();
    let mut errors = Vec::new();
    for n in 0..count {
        let key = |f: &str| format!("M{n}_{f}");
        let title = form.text(&key("TITLE")).trim().to_owned();
        let url = form.text(&key("URL")).trim().to_owned();
        if form.flag(&key("DEL")) || (title.is_empty() && url.is_empty()) {
            continue;
        }
        if title.is_empty() || url.is_empty() {
            errors.push(format!(
                "Item {}: both a name and a link are required.",
                n + 1
            ));
            continue;
        }
        let level = form
            .int(&key("LEVEL"))
            .and_then(|l| usize::try_from(l).ok())
            .unwrap_or(1)
            .clamp(1, MAX_LEVEL);
        rows.push((level, title, url));
    }
    (rows, errors)
}

fn view(
    page: &Page<'_>,
    name: Option<&str>,
    folder: Option<&str>,
    rows: &[(usize, String, String)],
    writable: bool,
    errors: Vec<String>,
) -> FormView {
    let total = rows.len() + NEW_ROWS;
    let levels: Vec<Choice> = (1..=MAX_LEVEL)
        .map(|l| Choice::new(l.to_string(), l.to_string()))
        .collect();
    let grid_rows = (0..total)
        .map(|n| {
            let row = rows.get(n);
            let key = |f: &str| format!("M{n}_{f}");
            vec![
                Field::new("select", key("LEVEL"), "")
                    .options(levels.clone())
                    .value(row.map_or(1, |r| r.0).to_string()),
                Field::new("text", key("TITLE"), "")
                    .value(row.map(|r| r.1.clone()).unwrap_or_default()),
                Field::new("text", key("URL"), "")
                    .value(row.map(|r| r.2.clone()).unwrap_or_default()),
                if row.is_some() {
                    Field::new("checkbox", key("DEL"), "")
                } else {
                    Field::readonly("", "")
                },
            ]
        })
        .collect();
    let mut fields = Vec::new();
    match name {
        Some(name) => {
            fields.push(Field::readonly("File", format!("{}/{name}.toml", menu::DIR)));
            fields.push(Field::readonly("Folder", folder.unwrap_or("/")));
        }
        None => fields.push(
            Field::new("text", "NAME", "Menu type")
                .value(page.req.form.text("NAME"))
                .required(true)
                .hint("ASCII letters, digits, _ and -; output in a template: {{ block(\"bx:menu\", name=\"…\") }}"),
        ),
    }
    fields.push(
        Field::grid(
            "Menu items",
            Grid {
                columns: ["Level", "Name", "Link", "Del."]
                    .iter()
                    .map(|c| (*c).to_owned())
                    .collect(),
                rows: grid_rows,
            },
        )
        .hint("A level 2 item is a subitem of the nearest level 1 item above it."),
    );
    let mut errors = errors;
    if !writable {
        errors.insert(0, "Insufficient permissions for the file.".into());
    }
    let mut links = vec![Link::new("Site structure", structure_url("/"))];
    if let (Some(name), Some(menu)) = (name, name.and_then(|n| page.site.project.menus.get(n))) {
        if folder.is_some() {
            links.push(Link::new("Site root menu", menu_edit_url(Some(name))));
        }
        for f in &menu.folders {
            links.push(Link::new(
                format!("Menu of folder {}", f.path),
                folder_menu_url(name, &f.path),
            ));
        }
    }
    FormView {
        title: match (name, folder) {
            (Some(name), Some(path)) => format!("Menu \"{name}\" of folder {path}"),
            (Some(name), None) => format!("Menu \"{name}\""),
            (None, _) => "New menu".into(),
        },
        tabs: vec![Tab::new("edit1", "Menu", fields)],
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        links,
        back_url: structure_url("/"),
        active_tab: "edit1".into(),
        hidden: vec![Choice::new("M_COUNT", total.to_string())],
        ..FormView::default()
    }
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = structure::require(page, 'R').await? >= groups::FULL_MODULE;
    let project = &page.site.project;
    let name = (page.req.query.get("new") != Some("Y")).then(|| page.req.query.text("name"));
    // Folder `/` holds the main menu items.
    let folder = match page.req.query.get("path").filter(|p| *p != "/") {
        Some(path) if name.is_some() && menu::is_folder(path) => Some(path.to_owned()),
        Some(_) => return Err(AdminError::NotFound),
        None => None,
    };
    let existing = match &name {
        Some(name) => Some(project.menus.get(name).ok_or(AdminError::NotFound)?),
        None => None,
    };
    let old: &[MenuItem] = match (existing, &folder) {
        (Some(menu), Some(path)) => menu.in_dir(path, "/").map_or(&[], |l| l.items),
        (Some(menu), None) => &menu.items,
        (None, _) => &[],
    };
    let mut rows = Vec::new();
    flatten(old, 1, &mut rows);
    if !page.req.is_post() {
        return page
            .form(&view(
                page,
                name.as_deref(),
                folder.as_deref(),
                &rows,
                writable,
                Vec::new(),
            ))
            .await;
    }
    if !writable {
        return Err(AdminError::Forbidden);
    }
    let form = &page.req.form;
    let target = name
        .clone()
        .unwrap_or_else(|| form.text("NAME").trim().to_owned());
    let (rows, mut errors) = rows_from(form);
    if name.is_none() {
        if !menu::is_name(&target) {
            errors.push("Menu type: ASCII letters, digits, _ and -.".into());
        } else if project.menus.contains_key(&target) {
            errors.push(format!("Menu \"{target}\" already exists."));
        }
    }
    if errors.is_empty() {
        let mut items = build(&rows);
        keep_extras(&mut items, old);
        let mut menu = existing.cloned().unwrap_or_default();
        match &folder {
            Some(path) => match menu.folder_mut(path) {
                Some(slot) => *slot = items,
                None => menu.folders.push(MenuFolder {
                    path: path.clone(),
                    items,
                    ..MenuFolder::default()
                }),
            },
            None => menu.items = items,
        }
        let text = menu
            .to_toml()
            .map_err(|e| AdminError::Internal(e.to_string()))?;
        let path = project.root.join(menu::DIR).join(format!("{target}.toml"));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| AdminError::Internal(format!("{}: {e}", parent.display())))?;
        }
        if let Err(found) = sf::save(page, &[(&path, Some(text))]).await? {
            errors = found;
        }
    }
    if !errors.is_empty() {
        return page
            .form(&view(
                page,
                name.as_deref(),
                folder.as_deref(),
                &rows,
                true,
                errors,
            ))
            .await;
    }
    let action = if name.is_some() {
        "menu.update"
    } else {
        "menu.add"
    };
    let what = match &folder {
        Some(path) => format!("{target} {path}"),
        None => target.clone(),
    };
    page.log(MODULE, action, "menu", &target, &what).await?;
    let to = if form.has("apply") {
        let edit = match &folder {
            Some(path) => folder_menu_url(&target, path),
            None => menu_edit_url(Some(&target)),
        };
        format!("{edit}&saved=Y")
    } else {
        structure_url("/")
    };
    Ok(see_other(&to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_become_tree() {
        let rows = vec![
            (1, "A".to_owned(), "/a/".to_owned()),
            (2, "A1".to_owned(), "/a/1/".to_owned()),
            (3, "A1x".to_owned(), "/a/1/x/".to_owned()),
            (1, "B".to_owned(), "/b/".to_owned()),
            (4, "B1".to_owned(), "/b/1/".to_owned()),
        ];
        let tree = build(&rows);
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[0].children[0].children[0].title, "A1x");
        // Level 4 right after 1 becomes a second-level subitem.
        assert_eq!(tree[1].children[0].title, "B1");
        let mut flat = Vec::new();
        flatten(&tree, 1, &mut flat);
        assert_eq!(flat[4].0, 2);
    }
}
