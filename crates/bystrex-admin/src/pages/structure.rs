//! "Content → Site structure → Files and folders": pages from
//! `pages/` by folder and menus from `menu/`. The file is the source of truth: the admin writes it,
//! checks it and reloads the site (`schema_files::save`).

use std::path::{Path, PathBuf};

use axum::response::Response;
use bystrex_core::block_call;
use bystrex_core::layout::core_component;
use bystrex_core::menu;
use bystrex_db::groups;

use super::schema_files as sf;
use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls::{self, enc};
use crate::view::{Cell, Column, Link, ListView, Row, RowAction};

/// "Structure management" permission module: `R` to view, `W` to change files.
pub(crate) const MODULE: &str = "fileman";

pub(crate) async fn letter(page: &Page<'_>) -> Result<char, AdminError> {
    Ok(groups::module_letter(page.db, &page.viewer.groups, MODULE).await?)
}

pub(crate) async fn require(page: &Page<'_>, need: char) -> Result<char, AdminError> {
    let have = letter(page).await?;
    if have < need {
        return Err(AdminError::Forbidden);
    }
    Ok(have)
}

pub(crate) fn structure_url(dir: &str) -> String {
    format!(
        "{}?lang=ru&path={}",
        urls::page("fileman_admin.php"),
        enc(dir)
    )
}

pub(crate) fn page_edit_url(file: &str) -> String {
    format!(
        "{}?lang=ru&path={}",
        urls::page("fileman_html_edit.php"),
        enc(file)
    )
}

pub(crate) fn new_page_url(dir: &str) -> String {
    format!(
        "{}?lang=ru&new=Y&dir={}",
        urls::page("fileman_html_edit.php"),
        enc(dir)
    )
}

pub(crate) fn menu_edit_url(name: Option<&str>) -> String {
    let page = urls::page("fileman_menu_edit.php");
    match name {
        Some(name) => format!("{page}?lang=ru&name={}", enc(name)),
        None => format!("{page}?lang=ru&new=Y"),
    }
}

/// A path inside `pages/`: segments of ASCII letters, digits, `_`, `-`, `.`, not hidden.
pub(crate) fn safe_rel(path: &str) -> bool {
    !path.is_empty()
        && path.split('/').all(|s| {
            !s.is_empty()
                && !s.starts_with('.')
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        })
}

/// Folder from the address: `/company` → `company`, `/` → empty.
pub(crate) fn dir_of(query: &str) -> Option<String> {
    let dir = query.trim_matches('/');
    (dir.is_empty() || safe_rel(dir)).then(|| dir.to_owned())
}

fn pages_dir(page: &Page<'_>) -> PathBuf {
    page.site.project.root.join("pages")
}

/// Site template files with block calls (recursive, `.html` only).
fn template_files(dir: &Path, root: &Path, out: &mut Vec<(String, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            template_files(&path, root, out);
        } else if path.extension().is_some_and(|e| e == "html") {
            if let Ok(text) = std::fs::read_to_string(&path) {
                let rel = path.strip_prefix(root).unwrap_or(&path);
                out.push((rel.to_string_lossy().replace('\\', "/"), text));
            }
        }
    }
}

/// Files where the menu is output by a `bx:menu` block with this name.
pub(crate) fn menu_users(page: &Page<'_>, name: &str) -> Vec<String> {
    let project = &page.site.project;
    let mut files: Vec<(String, String)> = project
        .pages
        .iter()
        .map(|p| (p.file.clone(), p.body.clone()))
        .collect();
    template_files(&project.template_dir(), &project.root, &mut files);
    files
        .into_iter()
        .filter(|(_, text)| {
            block_call::find(text).iter().any(|call| {
                core_component(&call.name) == "menu"
                    && call.arg("name").map(block_call::Arg::text).as_deref() == Some(name)
            })
        })
        .map(|(file, _)| file)
        .collect()
}

async fn delete(page: &Page<'_>, action: &str) -> Result<Vec<String>, AdminError> {
    if let Some(file) = action.strip_prefix("delete:") {
        let rel = file.strip_prefix("pages/").unwrap_or_default();
        let path = pages_dir(page).join(rel);
        if !safe_rel(rel) || !path.is_file() {
            return Ok(vec![format!("File {file} not found.")]);
        }
        if let Err(errors) = sf::save(page, &[(&path, None)]).await? {
            return Ok(errors);
        }
        page.log(MODULE, "page.delete", "file", file, file).await?;
    } else if let Some(name) = action.strip_prefix("delete_menu:") {
        let used = menu_users(page, name);
        if !used.is_empty() {
            return Ok(vec![format!(
                "Menu \"{name}\" is output in files: {}. Remove the menu block from them first.",
                used.join(", ")
            )]);
        }
        let path = page
            .site
            .project
            .root
            .join(menu::DIR)
            .join(format!("{name}.toml"));
        if !menu::is_name(name) || !path.is_file() {
            return Ok(vec![format!("Menu \"{name}\" not found.")]);
        }
        if let Err(errors) = sf::save(page, &[(&path, None)]).await? {
            return Ok(errors);
        }
        page.log(MODULE, "menu.delete", "menu", name, name).await?;
    }
    Ok(Vec::new())
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = require(page, 'R').await? >= groups::FULL_MODULE;
    let dir = dir_of(&page.req.query.text("path")).ok_or(AdminError::NotFound)?;
    let mut errors = Vec::new();
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        errors = delete(page, &page.req.form.text("row_action")).await?;
        if errors.is_empty() {
            return Ok(see_other(&structure_url(&format!("/{dir}"))));
        }
    }
    let project = &page.site.project;
    let mut rows = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(pages_dir(page).join(&dir))
        .map(|e| e.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    entries.sort();
    let prefix = if dir.is_empty() {
        String::new()
    } else {
        format!("{dir}/")
    };
    for path in entries.iter().filter(|p| p.is_dir()) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let open = structure_url(&format!("/{prefix}{name}"));
        rows.push(Row {
            id: format!("dir:{name}"),
            cells: vec![
                Cell::link(&name, open.clone()),
                Cell::text("Folder"),
                Cell::text(""),
                Cell::text(format!("pages/{prefix}{name}/")),
            ],
            actions: vec![RowAction::link("Open", open.clone())],
            edit_url: Some(open),
        });
    }
    for p in &project.pages {
        let Some(rel) = p.file.strip_prefix(&format!("pages/{prefix}")) else {
            continue;
        };
        if rel.contains('/') {
            continue;
        }
        let edit = page_edit_url(&p.file);
        let mut actions = vec![
            RowAction::link("Edit", edit.clone()),
            RowAction::link("Open on the site", &p.url),
        ];
        if writable {
            actions.push(
                RowAction::post("Delete", format!("delete:{}", p.file))
                    .confirm("Delete the page? The file will be deleted."),
            );
        }
        rows.push(Row {
            id: p.file.clone(),
            cells: vec![
                Cell::link(
                    p.title.clone().unwrap_or_else(|| rel.to_owned()),
                    edit.clone(),
                ),
                Cell::text("Page"),
                Cell::link(&p.url, &p.url),
                Cell::text(&p.file),
            ],
            actions,
            edit_url: Some(edit),
        });
    }
    if dir.is_empty() {
        for name in project.menus.keys() {
            let edit = menu_edit_url(Some(name));
            let mut actions = vec![RowAction::link("Edit", edit.clone())];
            if writable {
                actions.push(
                    RowAction::post("Delete", format!("delete_menu:{name}"))
                        .confirm("Delete the menu?"),
                );
            }
            rows.push(Row {
                id: format!("menu:{name}"),
                cells: vec![
                    Cell::link(format!("Menu \"{name}\""), edit.clone()),
                    Cell::text("Menu"),
                    Cell::text(""),
                    Cell::text(format!("{}/{name}.toml", menu::DIR)),
                ],
                actions,
                edit_url: Some(edit),
            });
        }
    } else {
        let folder = format!("/{dir}/");
        for (name, menu) in &project.menus {
            if menu.in_dir(&folder, "/").is_none() {
                continue;
            }
            let edit = super::menu_edit::folder_menu_url(name, &folder);
            rows.push(Row {
                id: format!("menu:{name}:{folder}"),
                cells: vec![
                    Cell::link(format!("Menu \"{name}\" of the folder"), edit.clone()),
                    Cell::text("Menu"),
                    Cell::text(""),
                    Cell::text(format!("{}/{name}.toml", menu::DIR)),
                ],
                actions: vec![RowAction::link("Edit", edit.clone())],
                edit_url: Some(edit),
            });
        }
    }
    let mut buttons = Vec::new();
    if writable {
        buttons.push(Link::new("New page", new_page_url(&format!("/{dir}"))));
        buttons.push(Link::new("New menu", menu_edit_url(None)));
    }
    buttons.push(Link::new(
        "Section properties",
        super::folder_edit::folder_url(&format!("/{dir}")),
    ));
    if let Some((up, _)) = format!("/{dir}")
        .rsplit_once('/')
        .filter(|_| !dir.is_empty())
    {
        buttons.push(Link::new(
            "Up one level",
            structure_url(if up.is_empty() { "/" } else { up }),
        ));
    }
    let view = ListView {
        title: format!("Site structure: /{prefix}"),
        buttons,
        columns: ["Name", "Type", "Address", "File"]
            .iter()
            .map(|t| Column {
                title: (*t).into(),
                sort_url: None,
                sorted: None,
            })
            .collect(),
        rows,
        errors,
        ..ListView::default()
    };
    page.list(&view).await
}
