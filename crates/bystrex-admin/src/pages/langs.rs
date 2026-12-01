//! "Product settings → Language settings" (`lang_admin.php`, `culture_admin.php`)
//! and "Sites → Site templates" (`template_admin.php`).
//! Language and regional settings are set on the site; here is a summary with a link to it.

use axum::response::Response;
use bystrex_core::sites::SiteConfig;

use super::site_form::dir_label;
use super::sites::{edit_url, template_names};
use super::Page;
use crate::error::AdminError;
use crate::urls;
use crate::view::{Cell, Column, Link, ListView, Row, RowAction};

/// Languages to pick in the site form: code (`LANGUAGE_ID`, BCP 47) and name.
pub(crate) const LANGUAGES: &[(&str, &str)] = &[
    ("ru", "Русский"),
    ("en", "English"),
    ("de", "Deutsch"),
    ("fr", "Français"),
    ("es", "Español"),
    ("it", "Italiano"),
    ("uk", "Українська"),
    ("be", "Беларуская"),
    ("kk", "Қазақша"),
    ("uz", "Oʻzbekcha"),
    ("zh", "中文"),
];

/// Admin interface language.
const ADMIN_LANG: &str = "ru";

pub(crate) fn urls() -> [(&'static str, String); 2] {
    [
        (
            "Interface languages",
            format!("{}?lang=ru", urls::page("lang_admin.php")),
        ),
        (
            "Regional settings",
            format!("{}?lang=ru", urls::page("culture_admin.php")),
        ),
    ]
}

pub(crate) fn templates_url() -> String {
    format!("{}?lang=ru", urls::page("template_admin.php"))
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

fn ids(sites: &[&SiteConfig]) -> String {
    sites
        .iter()
        .map(|s| s.id.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) async fn languages(page: &Page<'_>) -> Result<Response, AdminError> {
    page.require_main('R').await?;
    let sites = &page.site.project.config.sites;
    let mut codes: Vec<&str> = vec![ADMIN_LANG];
    for s in sites {
        if !codes.contains(&s.lang.as_str()) {
            codes.push(&s.lang);
        }
    }
    let rows = codes
        .into_iter()
        .enumerate()
        .map(|(n, code)| {
            let name = LANGUAGES
                .iter()
                .find(|(c, _)| *c == code)
                .map_or(code, |(_, name)| name);
            let used: Vec<&SiteConfig> = sites.iter().filter(|s| s.lang == code).collect();
            Row {
                id: code.to_owned(),
                cells: vec![
                    Cell::text(code),
                    Cell::flag(true),
                    Cell::text(name),
                    Cell::flag(n == 0),
                    Cell::text(ids(&used)),
                ],
                actions: used
                    .iter()
                    .map(|s| RowAction::link(format!("Site {}", s.id), edit_url(Some(&s.id))))
                    .collect(),
                edit_url: None,
            }
        })
        .collect();
    let view = ListView {
        title: "Interface languages".into(),
        columns: columns(&["ID", "Act.", "Name", "Admin interface", "Sites"]),
        rows,
        notice: Some(
            "The admin language is set in the user profile. The site language (site.lang in templates) is set in the site settings."
                .into(),
        ),
        ..ListView::default()
    };
    page.list(&view).await
}

pub(crate) async fn cultures(page: &Page<'_>) -> Result<Response, AdminError> {
    page.require_main('R').await?;
    let rows = page
        .site
        .project
        .config
        .sites
        .iter()
        .map(|s| {
            let edit = edit_url(Some(&s.id));
            Row {
                id: s.id.clone(),
                cells: vec![
                    Cell::link(format!("[{}] {}", s.id, s.name), edit.clone()),
                    Cell::text(s.date_format()),
                    Cell::text(s.datetime_format()),
                    Cell::text(if s.week_start() == 0 {
                        "Sunday"
                    } else {
                        "Monday"
                    }),
                    Cell::text("UTF-8"),
                    Cell::text(if s.rtl {
                        "right to left"
                    } else {
                        "left to right"
                    }),
                ],
                actions: vec![RowAction::link("Edit", edit.clone())],
                edit_url: Some(edit),
            }
        })
        .collect();
    let view = ListView {
        title: "Regional settings".into(),
        columns: columns(&[
            "Site",
            "Date format",
            "Date and time format",
            "First day of the week",
            "Encoding",
            "Text direction",
        ]),
        rows,
        notice: Some(
            "Formats are set for each site and are available to templates as site.date_format."
                .into(),
        ),
        ..ListView::default()
    };
    page.list(&view).await
}

pub(crate) async fn templates(page: &Page<'_>) -> Result<Response, AdminError> {
    page.require_main('R').await?;
    let sites = &page.site.project.config.sites;
    let mut names = template_names(page);
    let shared = page.site.project.root.join("local/templates/.default");
    if shared.is_dir() {
        names.insert(0, ".default".into());
    }
    let rows = names
        .into_iter()
        .map(|name| {
            let used: Vec<&SiteConfig> = sites
                .iter()
                .filter(|s| {
                    s.template() == name || s.template_rule.iter().any(|r| r.template == name)
                })
                .collect();
            let folder = format!("local/templates/{name}");
            let files = super::structure_url(&folder);
            let what = if name == ".default" {
                "component templates shared by all sites".to_owned()
            } else {
                used.iter()
                    .map(|s| format!("{} ({})", s.id, dir_label(&s.site_dir)))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            Row {
                id: name.clone(),
                cells: vec![
                    Cell::link(&name, files.clone()),
                    Cell::text(folder),
                    Cell::text(what),
                ],
                actions: vec![RowAction::link("Template files", files.clone())],
                edit_url: Some(files),
            }
        })
        .collect();
    let view = ListView {
        title: "Site templates".into(),
        buttons: vec![Link::new("Site list", super::sites::list_url())],
        columns: columns(&["Template", "Folder", "Sites"]),
        rows,
        notice: Some(
            "The template is chosen in the site settings, including by condition: for a folder or by a URL parameter."
                .into(),
        ),
        ..ListView::default()
    };
    page.list(&view).await
}
