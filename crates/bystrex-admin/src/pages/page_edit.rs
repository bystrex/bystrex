//! A site page in the admin: title, description, template, properties and content
//! of the `pages/<path>.html|.md` file. A new page is created in a folder from "Site structure".

use axum::response::Response;
use bystrex_core::pages::{self, Page as SitePage, PageFormat, DEFAULT_PAGE_LAYOUT};
use bystrex_db::groups;

use super::schema_files as sf;
use super::structure::{self, dir_of, page_edit_url, safe_rel, structure_url, MODULE};
use super::Page;
use crate::error::AdminError;
use crate::params::Params;
use crate::see_other;
use crate::view::{Choice, Field, FormView, Link, Tab};

/// Page wrapper templates: `.html` files in the root of the site template folder.
fn layouts(page: &Page<'_>) -> Vec<Choice> {
    let mut names: Vec<String> = std::fs::read_dir(page.site.project.template_dir())
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.path().is_file())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(".html") && n != "404.html")
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names.iter().map(|n| Choice::new(n, n)).collect()
}

fn blank(dir: &str) -> SitePage {
    SitePage {
        url: String::new(),
        file: format!("pages/{dir}"),
        format: PageFormat::Html,
        title: None,
        description: None,
        legacy_path: None,
        layout: None,
        properties: Default::default(),
        body: String::new(),
        body_line_offset: 0,
    }
}

fn from_form(form: &Params, mut p: SitePage) -> SitePage {
    let opt = |key: &str| Some(form.text(key).trim().to_owned()).filter(|v| !v.is_empty());
    p.title = opt("TITLE");
    p.description = opt("DESCRIPTION");
    p.legacy_path = opt("LEGACY_PATH");
    p.layout = opt("LAYOUT").filter(|l| l != DEFAULT_PAGE_LAYOUT);
    // The browser sends line breaks as CRLF; the file uses LF.
    p.body = form.text("CONTENT").replace("\r\n", "\n");
    p
}

fn view(
    page: &Page<'_>,
    p: &SitePage,
    new: Option<&str>,
    writable: bool,
    errors: Vec<String>,
) -> FormView {
    let text = |name: &str, label: &str, value: &Option<String>| {
        Field::new("text", name, label).value(value.clone().unwrap_or_default())
    };
    let mut main = Vec::new();
    match new {
        Some(dir) => main.push(
            Field::new("text", "FILENAME", "File name")
                .value(page.req.form.text("FILENAME"))
                .required(true)
                .hint(format!(
                    "in folder /{dir}: name.html or name.md; index.html is the folder's main page"
                )),
        ),
        None => {
            main.push(Field::readonly("File", &p.file));
            main.push(Field::readonly("Address", &p.url));
        }
    }
    main.extend([
        text("TITLE", "Title", &p.title),
        text(
            "DESCRIPTION",
            "Description (META DESCRIPTION)",
            &p.description,
        ),
        Field::new("select", "LAYOUT", "Page template")
            .options(layouts(page))
            .value(p.layout()),
        text("LEGACY_PATH", "Old address", &p.legacy_path)
            .hint("the address on the old site: it will redirect here"),
    ]);
    let sent = page.req.is_post().then_some(&page.req.form);
    let props = super::page_props::PAGE.fields(&p.properties, sent);
    let content = vec![Field::new("textarea", "CONTENT", "Content")
        .value(&p.body)
        .hint("HTML with block calls {{ block(...) }} or Markdown — by file extension")];
    let dir = p
        .file
        .strip_prefix("pages/")
        .and_then(|f| f.rsplit_once('/').map(|(d, _)| d))
        .unwrap_or_default();
    let mut links = vec![Link::new(
        "Site structure",
        structure_url(&format!("/{dir}")),
    )];
    if new.is_none() {
        links.push(Link::new("Open on the site", &p.url));
    }
    let mut errors = errors;
    if !writable {
        errors.insert(0, "Insufficient permissions for the file.".into());
    }
    FormView {
        title: match new {
            Some(_) => "New page".into(),
            None => format!("Page \"{}\"", p.title.as_deref().unwrap_or(&p.file)),
        },
        tabs: vec![
            Tab::new("edit1", "Page", main),
            Tab::new("edit2", "Content", content),
            Tab::new("edit3", "Properties", props),
        ],
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        links,
        back_url: structure_url(&format!("/{dir}")),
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
    let query = &page.req.query;
    if query.get("new") != Some("Y") {
        if let Some(path) = query.get("path").filter(|p| super::area_edit::is_area(p)) {
            return super::area_edit::show(page, path).await;
        }
    }
    let writable = structure::require(page, 'R').await? >= groups::FULL_MODULE;
    let project = &page.site.project;
    let new_dir = match query.get("new") {
        Some("Y") => Some(dir_of(&query.text("dir")).ok_or(AdminError::NotFound)?),
        _ => None,
    };
    let current = match &new_dir {
        Some(dir) => blank(&if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        }),
        None => {
            let file = query.text("path");
            project
                .pages
                .iter()
                .find(|p| p.file == file)
                .cloned()
                .ok_or(AdminError::NotFound)?
        }
    };
    if !page.req.is_post() {
        return page
            .form(&view(
                page,
                &current,
                new_dir.as_deref(),
                writable,
                Vec::new(),
            ))
            .await;
    }
    if !writable {
        return Err(AdminError::Forbidden);
    }
    let form = &page.req.form;
    let mut edited = from_form(form, current.clone());
    let mut errors = Vec::new();
    match super::page_props::PAGE.parse(form) {
        Ok(props) => edited.properties = props,
        Err(e) => errors.push(e),
    }
    if let Some(dir) = &new_dir {
        let name = form.text("FILENAME").trim().to_owned();
        let rel = if dir.is_empty() {
            name.clone()
        } else {
            format!("{dir}/{name}")
        };
        match pages::url_for(&rel).filter(|_| safe_rel(&rel)) {
            None => errors
                .push("File name: ASCII letters, digits, _ and -, extension .html or .md.".into()),
            Some((url, format)) => {
                if let Some(other) = project.pages.iter().find(|p| p.url == url) {
                    errors.push(format!(
                        "A page with address {url} already exists: {}.",
                        other.file
                    ));
                }
                edited.url = url;
                edited.format = format;
                edited.file = format!("pages/{rel}");
            }
        }
    }
    if errors.is_empty() && edited.format == PageFormat::Html {
        if let Err(e) = minijinja::Environment::new().template_from_str(&edited.body) {
            errors.push(format!("Content markup error: {e}"));
        }
    }
    if errors.is_empty() {
        let path = project.root.join(&edited.file);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| AdminError::Internal(format!("{}: {e}", parent.display())))?;
        }
        if let Err(found) = sf::save(page, &[(&path, Some(pages::compose(&edited)))]).await? {
            errors = found;
        }
    }
    if !errors.is_empty() {
        return page
            .form(&view(page, &edited, new_dir.as_deref(), true, errors))
            .await;
    }
    let action = if new_dir.is_some() {
        "page.add"
    } else {
        "page.update"
    };
    page.log(
        MODULE,
        action,
        "file",
        &edited.file,
        edited.title.as_deref().unwrap_or(&edited.file),
    )
    .await?;
    let dir = edited
        .file
        .strip_prefix("pages/")
        .and_then(|f| f.rsplit_once('/').map(|(d, _)| d.to_owned()))
        .unwrap_or_default();
    let to = if form.has("apply") {
        format!(
            "{}&saved=Y&tab={}",
            page_edit_url(&edited.file),
            crate::urls::enc(&form.text("active_tab"))
        )
    } else {
        structure_url(&format!("/{dir}"))
    };
    Ok(see_other(&to))
}
