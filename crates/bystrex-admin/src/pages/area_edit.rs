//! An include area in the admin: `fileman_html_edit.php?path=areas/…`, as in
//! Bitrix, where an area is edited with the same file editor as a page.
//! The file is from `areas/` or the site template's include areas folder
//! (`bystrex_core::areas::editable`); permissions are the `fileman` module: R to view, W to change.
//! A form opened from edit mode returns to the site page (`back`).

use axum::response::Response;
use bystrex_core::areas::{self, MAX_AREA};
use bystrex_db::groups;

use super::element_site::{back, keep_back};
use super::schema_files as sf;
use super::structure::{self, page_edit_url, structure_url, MODULE};
use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::view::{Field, FormView, Link, Tab};

/// The path from `path=` leads not to a page but to an include area.
pub(crate) fn is_area(path: &str) -> bool {
    !path.starts_with("pages/")
}

fn view(page: &Page<'_>, rel: &str, text: &str, writable: bool, errors: Vec<String>) -> FormView {
    let main = vec![
        Field::readonly("File", rel),
        Field::new("textarea", "CONTENT", "Content")
            .value(text)
            .hint("HTML with block calls {{ block(...) }}; sees the page's site, request and seo"),
    ];
    let mut links = Vec::new();
    if let Some(back) = back(page) {
        links.push(Link::new("Back to the site", back));
    }
    let mut errors = errors;
    if !writable {
        errors.insert(0, "Insufficient permissions for the file.".into());
    }
    FormView {
        title: format!("Include area \"{rel}\""),
        tabs: vec![Tab::new("edit1", "Area", main)],
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        links,
        back_url: back(page).unwrap_or_else(|| structure_url("/")),
        active_tab: "edit1".to_owned(),
        ..FormView::default()
    }
}

pub(crate) async fn show(page: &Page<'_>, rel: &str) -> Result<Response, AdminError> {
    let writable = structure::require(page, 'R').await? >= groups::FULL_MODULE;
    let project = &page.site.project;
    let path = areas::editable(&project.root, rel).ok_or(AdminError::NotFound)?;
    if !page.req.is_post() {
        let text = std::fs::read_to_string(&path)
            .map_err(|e| AdminError::Internal(format!("{rel}: {e}")))?;
        return page
            .form(&view(page, rel, &text, writable, Vec::new()))
            .await;
    }
    if !writable {
        return Err(AdminError::Forbidden);
    }
    let form = &page.req.form;
    // The browser sends line breaks as CRLF; the file uses LF.
    let text = form.text("CONTENT").replace("\r\n", "\n");
    let mut errors = Vec::new();
    if text.len() > MAX_AREA {
        errors.push("The area is larger than 1 MB.".to_owned());
    } else if let Err(e) = minijinja::Environment::new().template_from_str(&text) {
        errors.push(format!("Content markup error: {e}"));
    }
    if errors.is_empty() {
        if let Err(found) = sf::save(page, &[(&path, Some(text.clone()))]).await? {
            errors = found;
        }
    }
    if !errors.is_empty() {
        return page.form(&view(page, rel, &text, true, errors)).await;
    }
    page.log(MODULE, "area.update", "file", rel, rel).await?;
    let to = match back(page) {
        Some(back) if !form.has("apply") => back,
        _ => keep_back(page, format!("{}&saved=Y", page_edit_url(rel))),
    };
    Ok(see_other(&to))
}
