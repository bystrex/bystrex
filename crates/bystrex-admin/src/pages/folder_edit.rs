//! "Section properties": the section name for the breadcrumb and
//! the properties the folder's pages inherit; the file is
//! `pages/<folder>/_section.toml`, like Bitrix's `.section.php`.

use std::path::{Path, PathBuf};

use axum::response::Response;
use bystrex_core::page_dirs::{self, Section};
use bystrex_db::groups;

use super::page_props::FOLDER;
use super::schema_files as sf;
use super::structure::{self, dir_of, structure_url, MODULE};
use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls::{self, enc};
use crate::view::{Field, FormView, Link, Tab};

pub(crate) fn folder_url(dir: &str) -> String {
    format!(
        "{}?lang=ru&path={}",
        urls::page("fileman_folder.php"),
        enc(dir)
    )
}

/// Section file of folder `dir`: the folder exists and no part of the path is a link.
fn section_file(root: &Path, dir: &str) -> Option<PathBuf> {
    let mut path = root.join("pages");
    for part in dir.split('/').filter(|p| !p.is_empty()) {
        path.push(part);
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if !meta.is_dir() {
            return None;
        }
    }
    path.push(page_dirs::FILE);
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if !meta.is_file() => None,
        _ => Some(path),
    }
}

fn view(page: &Page<'_>, url: &str, section: &Section, errors: Vec<String>) -> FormView {
    let sent = page.req.is_post().then_some(&page.req.form);
    let name = match sent {
        Some(form) => form.text("NAME"),
        None => section.name.clone().unwrap_or_default(),
    };
    let main = vec![
        Field::readonly("Folder", url),
        Field::new("text", "NAME", "Section name")
            .value(name)
            .hint("shown in the breadcrumbs"),
    ];
    FormView {
        title: format!("Section properties {url}"),
        tabs: vec![
            Tab::new("edit1", "Section", main),
            Tab::new(
                "edit2",
                "Properties",
                FOLDER.fields(&section.properties, sent),
            ),
        ],
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        links: vec![Link::new("Site structure", structure_url(url))],
        back_url: structure_url(url),
        active_tab: page
            .req
            .form
            .get("active_tab")
            .or(page.req.query.get("tab"))
            .unwrap_or("edit1")
            .to_owned(),
        ..FormView::default()
    }
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = structure::require(page, 'R').await? >= groups::FULL_MODULE;
    let dir = dir_of(&page.req.query.text("path")).ok_or(AdminError::NotFound)?;
    let url = if dir.is_empty() {
        "/".to_owned()
    } else {
        format!("/{dir}/")
    };
    let project = &page.site.project;
    let path = section_file(&project.root, &dir).ok_or(AdminError::NotFound)?;
    let current = project.sections.get(&url).cloned().unwrap_or_default();
    if !page.req.is_post() {
        let mut errors = Vec::new();
        if !writable {
            errors.push("Insufficient permissions for the file.".into());
        }
        return page.form(&view(page, &url, &current, errors)).await;
    }
    if !writable {
        return Err(AdminError::Forbidden);
    }
    let form = &page.req.form;
    let name = form
        .text("NAME")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut errors = Vec::new();
    let properties = FOLDER.parse(form).unwrap_or_else(|e| {
        errors.push(e);
        Default::default()
    });
    let section = Section {
        name: Some(name).filter(|n| !n.is_empty()),
        properties,
    };
    if errors.is_empty() {
        // An empty section means no file.
        let text = if section == Section::default() {
            None
        } else {
            Some(page_dirs::compose(&section).map_err(|e| AdminError::Internal(e.to_string()))?)
        };
        if let Err(found) = sf::save(page, &[(&path, text)]).await? {
            errors = found;
        }
    }
    if !errors.is_empty() {
        return page.form(&view(page, &url, &section, errors)).await;
    }
    let rel = path
        .strip_prefix(&project.root)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    page.log(
        MODULE,
        "folder.update",
        "file",
        &rel,
        section.name.as_deref().unwrap_or(&url),
    )
    .await?;
    let to = if form.has("apply") {
        format!(
            "{}&saved=Y&tab={}",
            folder_url(&url),
            enc(&form.text("active_tab"))
        )
    } else {
        structure_url(&url)
    };
    Ok(see_other(&to))
}
