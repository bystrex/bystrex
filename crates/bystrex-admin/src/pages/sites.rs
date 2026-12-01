//! "Product settings → Sites → Site list" (`site_admin.php`, `site_edit.php`).
//! Sites are `[[site]]` in `bystrex.toml`: the admin writes the file,
//! checks it like `bystrex check` and reloads the site. Permissions are the main module:
//! `R` to view, `W` to change.

use axum::response::Response;
use bystrex_core::sites::{self, file, SiteConfig};
use bystrex_db::groups;

use super::schema_files as sf;
use super::site_form::{self, dir_label};
use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls::{self, enc};
use crate::view::{Cell, Choice, Column, FormView, Link, ListView, Row, RowAction};

pub(crate) fn list_url() -> String {
    format!("{}?lang=ru", urls::page("site_admin.php"))
}

pub(crate) fn edit_url(id: Option<&str>) -> String {
    match id {
        Some(id) => format!("{}?lang=ru&LID={}", urls::page("site_edit.php"), enc(id)),
        None => format!("{}?lang=ru", urls::page("site_edit.php")),
    }
}

fn columns(titles: &[&str]) -> Vec<Column> {
    titles
        .iter()
        .map(|t| Column {
            title: (*t).into(),
            sort_url: None,
            sorted: None,
        })
        .collect()
}

/// Writes sites to `bystrex.toml` and reloads the site; validation errors come as a list.
async fn write(page: &Page<'_>, list: &[SiteConfig]) -> Result<Vec<String>, AdminError> {
    let path = page.site.project.root.join("bystrex.toml");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let text = file::replace(&text, list)
        .map_err(|e| AdminError::Internal(format!("bystrex.toml not written: {e}")))?;
    Ok(sf::save(page, &[(&path, Some(text))])
        .await?
        .err()
        .unwrap_or_default())
}

/// Why the site cannot be deleted.
fn blocker(page: &Page<'_>, id: &str) -> Option<String> {
    let project = &page.site.project;
    let index = project.config.sites.iter().position(|s| s.id == id)?;
    if index == sites::default_index(&project.config.sites) {
        return Some(
            "The default site cannot be deleted: make another site the default first.".into(),
        );
    }
    let bound: Vec<&str> = project
        .iblocks
        .iter()
        .filter(|i| i.header.sites.iter().any(|s| s == id))
        .map(|i| i.code())
        .collect();
    (!bound.is_empty()).then(|| {
        format!(
            "Site {id} has linked infoblocks: {}. Unlink them first.",
            bound.join(", ")
        )
    })
}

pub(crate) async fn list(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = page.require_main('R').await? >= groups::FULL_MODULE;
    let config = &page.site.project.config;
    let mut errors = Vec::new();
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        let action = page.req.form.text("row_action");
        if let Some(id) = action.strip_prefix("delete:") {
            if config.site_by_id(id).is_none() {
                return Err(AdminError::NotFound);
            }
            match blocker(page, id) {
                Some(why) => errors.push(why),
                None => {
                    let rest: Vec<SiteConfig> = config
                        .sites
                        .iter()
                        .filter(|s| s.id != id)
                        .cloned()
                        .collect();
                    errors = write(page, &rest).await?;
                    if errors.is_empty() {
                        page.log("main", "site.delete", "site", id, id).await?;
                    }
                }
            }
        }
        if errors.is_empty() {
            return Ok(see_other(&list_url()));
        }
    }
    let default = sites::default_index(&config.sites);
    let mut ordered: Vec<(usize, &SiteConfig)> = config.sites.iter().enumerate().collect();
    ordered.sort_by_key(|(_, s)| (s.sort, s.id.clone()));
    let rows = ordered
        .into_iter()
        .map(|(n, s)| {
            let edit = edit_url(Some(&s.id));
            let mut actions = vec![RowAction::link("Edit", edit.clone())];
            if writable {
                actions.push(RowAction::link(
                    "Copy",
                    format!("{}&COPY_ID={}", edit_url(None), enc(&s.id)),
                ));
                actions.push(
                    RowAction::post("Delete", format!("delete:{}", s.id))
                        .confirm("Delete the site? Pages and data will stay."),
                );
            }
            Row {
                id: s.id.clone(),
                cells: vec![
                    Cell::flag(s.active),
                    Cell::num(s.sort),
                    Cell::link(&s.name, edit.clone()),
                    Cell::text(dir_label(&s.site_dir)),
                    Cell::flag(n == default),
                    Cell::link(&s.id, edit.clone()),
                ],
                actions,
                edit_url: Some(edit),
            }
        })
        .collect();
    let view = ListView {
        title: "Sites".into(),
        buttons: if writable {
            vec![Link::new("Add site", edit_url(None))]
        } else {
            Vec::new()
        },
        columns: columns(&["Act.", "Sort", "Name", "Folder", "Default", "ID"]),
        rows,
        errors,
        notice: Some(
            "Sites are [[site]] in bystrex.toml. A site menu is menu/<ID>/<name>.toml, otherwise the shared menu/<name>.toml."
                .into(),
        ),
        ..ListView::default()
    };
    page.list(&view).await
}

/// Site template folders: `local/templates/*`, except the shared `.default`.
pub(super) fn template_names(page: &Page<'_>) -> Vec<String> {
    let dir = page.site.project.root.join("local/templates");
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.path().is_dir())
                .filter_map(|e| e.file_name().to_str().map(str::to_owned))
                .filter(|name| !name.starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn view(page: &Page<'_>, site: &SiteConfig, existing: bool, errors: Vec<String>) -> FormView {
    let (tabs, rules) = site_form::tabs(site, existing, &template_names(page));
    FormView {
        title: if existing {
            format!("Site {}", site.id)
        } else {
            "New site".into()
        },
        tabs,
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        links: vec![Link::new("Site list", list_url())],
        back_url: list_url(),
        active_tab: page
            .req
            .form
            .get("active_tab")
            .unwrap_or("edit1")
            .to_owned(),
        hidden: vec![Choice::new("R_COUNT", rules.to_string())],
        ..FormView::default()
    }
}

/// A free ID for a new site: s2, s3, ...
fn next_id(list: &[SiteConfig]) -> String {
    (2..)
        .map(|n| format!("s{n}"))
        .find(|id| !list.iter().any(|s| &s.id == id))
        .unwrap_or_default()
}

pub(crate) async fn edit(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = page.require_main('R').await? >= groups::FULL_MODULE;
    let config = &page.site.project.config;
    let id = page.req.query.get("LID").map(str::to_owned);
    let current = match &id {
        Some(id) => Some(config.site_by_id(id).ok_or(AdminError::NotFound)?.clone()),
        None => None,
    };
    let existing = current.is_some();
    let base = current.clone().unwrap_or_else(|| {
        let copy = page
            .req
            .query
            .get("COPY_ID")
            .and_then(|c| config.site_by_id(c));
        SiteConfig {
            id: next_id(&config.sites),
            is_default: false,
            ..copy.cloned().unwrap_or_default()
        }
    });
    if !page.req.is_post() {
        let mut errors = Vec::new();
        if !writable {
            errors.push("Insufficient permissions to edit.".into());
        }
        return page.form(&view(page, &base, existing, errors)).await;
    }
    if !writable {
        return Err(AdminError::Forbidden);
    }
    let form = &page.req.form;
    let new_id = match &current {
        Some(site) => site.id.clone(),
        None => form.text("LID").trim().to_owned(),
    };
    let site = site_form::from_form(form, new_id.clone());
    let mut errors = Vec::new();
    if !existing && config.site_by_id(&new_id).is_some() {
        errors.push(format!("A site with ID {new_id} already exists."));
    }
    if site.name.is_empty() {
        errors.push("Enter the site name.".into());
    }
    let mut list = config.sites.clone();
    match list.iter_mut().find(|s| s.id == new_id) {
        Some(slot) if existing => *slot = site.clone(),
        _ => list.push(site.clone()),
    }
    if site.is_default {
        for other in list.iter_mut().filter(|s| s.id != new_id) {
            other.is_default = false;
        }
    }
    if errors.is_empty() {
        errors = sites::problems(&list);
    }
    if errors.is_empty() {
        errors = write(page, &list).await?;
    }
    if !errors.is_empty() {
        return page.form(&view(page, &site, existing, errors)).await;
    }
    let action = if existing { "site.update" } else { "site.add" };
    page.log("main", action, "site", &new_id, &site.name)
        .await?;
    let to = if form.has("apply") {
        format!("{}&saved=Y", edit_url(Some(&new_id)))
    } else {
        list_url()
    };
    Ok(see_other(&to))
}
