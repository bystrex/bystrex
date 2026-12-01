//! "Settings → Tools → Backup" (`dump.php`): database backups
//! in `data/backup`. Create, download, delete; restore with `bystrex restore`
//! while the server is stopped. Only for full access to the main module.

use axum::body::Body;
use axum::http::{header, HeaderValue, Request};
use axum::response::Response;
use bystrex_db::{backup, groups};
use tower_http::services::ServeFile;

use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls;
use crate::view::{Cell, Column, Field, FormView, Link, ListView, Row, RowAction, Tab};

const PAGE: &str = "dump.php";

fn list_url() -> String {
    format!("{}?lang=ru", urls::page(PAGE))
}

fn download_url(name: &str) -> String {
    format!("{}&download={}", list_url(), urls::enc(name))
}

/// Human-readable size: `12.3 MB`.
fn human(size: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = size as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{size} B")
    } else {
        format!("{value:.1} {}", UNITS[unit]).replace('.', ",")
    }
}

async fn download(page: &Page<'_>, name: &str) -> Result<Response, AdminError> {
    let path = backup::dir(&page.site.project.root).join(name);
    if !backup::is_name(name) || !path.is_file() {
        return Err(AdminError::NotFound);
    }
    let request = Request::new(Body::empty());
    let response = ServeFile::new(&path)
        .try_call(request)
        .await
        .map_err(|e| AdminError::Internal(format!("{}: {e}", path.display())))?;
    let mut response = response.map(Body::new);
    let disposition = HeaderValue::from_str(&format!("attachment; filename=\"{name}\""))
        .map_err(|e| AdminError::Internal(e.to_string()))?;
    response
        .headers_mut()
        .insert(header::CONTENT_DISPOSITION, disposition);
    page.log("main", "backup.download", "backup", name, name)
        .await?;
    Ok(response)
}

async fn delete(page: &Page<'_>, name: &str) -> Result<Vec<String>, AdminError> {
    let path = backup::dir(&page.site.project.root).join(name);
    if !backup::is_name(name) || !path.is_file() {
        return Ok(vec![format!("Backup {name} not found.")]);
    }
    std::fs::remove_file(&path)
        .map_err(|e| AdminError::Internal(format!("{}: {e}", path.display())))?;
    page.log("main", "backup.delete", "backup", name, name)
        .await?;
    Ok(Vec::new())
}

/// The create page: what goes into the backup and how to restore it.
async fn create(page: &Page<'_>) -> Result<Response, AdminError> {
    if page.req.is_post() {
        let file = backup::create(page.db, &page.site.project.root).await?;
        let text = format!("{} ({})", file.name, human(file.size));
        page.log("main", "backup.create", "backup", &file.name, text)
            .await?;
        return Ok(see_other(&format!(
            "{}&created={}",
            list_url(),
            urls::enc(&file.name)
        )));
    }
    let fields = vec![
        Field::readonly("What is saved", "the whole database: elements, users, settings, log"),
        Field::readonly("Where", format!("{}/ in the project folder", backup::DIR)),
        Field::readonly(
            "Project files",
            "schema, pages, templates and uploaded files (data/upload) are not in the backup: keep them in git and copy them separately",
        ),
        Field::readonly(
            "Restore",
            "stop the server and run bystrex restore data/backup/<file>; the current database is saved next to it before replacement",
        ),
    ];
    let view = FormView {
        title: "New backup".into(),
        tabs: vec![Tab::new("edit1", "Database backup", fields)],
        links: vec![Link::new("Backups", list_url())],
        back_url: list_url(),
        active_tab: "edit1".into(),
        ..FormView::default()
    };
    page.form(&view).await
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    page.require_main(groups::FULL_MODULE).await?;
    let query = &page.req.query;
    if let Some(name) = query.get("download") {
        return download(page, name).await;
    }
    if query.get("new") == Some("Y") {
        return create(page).await;
    }
    let mut errors = Vec::new();
    if page.req.is_post() {
        let action = page.req.form.text("row_action");
        if let Some(name) = action.strip_prefix("delete:") {
            errors = delete(page, name).await?;
        }
        if errors.is_empty() {
            return Ok(see_other(&list_url()));
        }
    }
    let root = &page.site.project.root;
    let rows = backup::list(root)
        .into_iter()
        .map(|file| Row {
            id: file.name.clone(),
            cells: vec![
                Cell::link(&file.name, download_url(&file.name)),
                Cell::text(human(file.size)),
            ],
            actions: vec![
                RowAction::link("Download", download_url(&file.name)),
                RowAction::post("Delete", format!("delete:{}", file.name))
                    .confirm("Delete the backup? The file will be deleted."),
            ],
            edit_url: None,
        })
        .collect();
    let notice = query.get("created").map(|name| {
        format!(
            "Backup {name} created. To restore: stop the server, replace the {} file with it and start the server again.",
            page.site.project.db_path().strip_prefix(root).unwrap_or(&page.site.project.db_path()).display()
        )
    });
    let view = ListView {
        title: "Backup".into(),
        buttons: vec![Link::new("Create backup", format!("{}&new=Y", list_url()))],
        columns: ["File", "Size"]
            .iter()
            .map(|t| Column {
                title: (*t).into(),
                sort_url: None,
                sorted: None,
            })
            .collect(),
        rows,
        notice,
        errors,
        ..ListView::default()
    };
    page.list(&view).await
}
