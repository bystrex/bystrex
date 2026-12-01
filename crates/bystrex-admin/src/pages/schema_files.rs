//! Shared by the infoblock settings screens: permission on the
//! "Information blocks" module, addresses and writing project files. The file is the source of truth:
//! the admin writes it, checks it the same way as `bystrex check` and reloads the site.

use std::path::Path;
use std::sync::Arc;

use bystrex_core::{files, Project};
use bystrex_db::groups;
use bystrex_web::site::Site;

use super::Page;
use crate::error::AdminError;
use crate::urls::{self, enc};

/// "Information blocks" module permission: `R` to view settings, `W` to change.
pub(crate) async fn letter(page: &Page<'_>) -> Result<char, AdminError> {
    Ok(groups::module_letter(page.db, &page.viewer.groups, "iblock").await?)
}

pub(crate) async fn require(page: &Page<'_>, need: char) -> Result<char, AdminError> {
    let have = letter(page).await?;
    if have < need {
        return Err(AdminError::Forbidden);
    }
    Ok(have)
}

pub(crate) fn types_url() -> String {
    format!("{}?lang=ru", urls::page("iblock_type_admin.php"))
}

pub(crate) fn type_edit_url(id: Option<&str>) -> String {
    let id = id.map(|id| format!("&ID={}", enc(id))).unwrap_or_default();
    format!("{}?lang=ru{id}", urls::page("iblock_type_edit.php"))
}

pub(crate) fn iblocks_url(type_id: &str) -> String {
    format!(
        "{}?type={}&lang=ru&admin=Y",
        urls::page("iblock_admin.php"),
        enc(type_id)
    )
}

pub(crate) fn iblock_edit_url(type_id: &str, id: Option<i64>) -> String {
    let id = id.map(|id| format!("&ID={id}")).unwrap_or_default();
    format!(
        "{}?type={}&lang=ru&admin=Y{id}",
        urls::page("iblock_edit.php"),
        enc(type_id)
    )
}

/// Writes (`Some`) or deletes (`None`) project files and reloads the site.
/// If the written files have errors, restores the previous content and returns the errors.
pub(crate) async fn save(
    page: &Page<'_>,
    changes: &[(&Path, Option<String>)],
) -> Result<Result<Arc<Site>, Vec<String>>, AdminError> {
    let root = page.site.project.root.clone();
    let mut previous = Vec::new();
    for (path, _) in changes {
        previous.push(std::fs::read_to_string(path).ok());
    }
    let restore = |previous: &[Option<String>]| -> Result<(), AdminError> {
        for ((path, _), old) in changes.iter().zip(previous) {
            put(path, old.as_deref())?;
        }
        Ok(())
    };
    for (path, text) in changes {
        if let Err(e) = put(path, text.as_deref()) {
            restore(&previous)?;
            return Err(e);
        }
    }
    let rel: Vec<String> = changes
        .iter()
        .map(|(p, _)| {
            p.strip_prefix(&root)
                .unwrap_or(p)
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    let (_, diags) = Project::load_lenient(&root);
    let errors: Vec<String> = diags
        .iter()
        .filter(|d| d.is_error() && rel.contains(&d.file))
        .map(|d| d.message.clone())
        .collect();
    if !errors.is_empty() {
        restore(&previous)?;
        return Ok(Err(errors));
    }
    match page.admin.app.reload().await {
        Ok(site) => Ok(Ok(site)),
        Err(e) => {
            restore(&previous)?;
            // The previous file version was already checked: a reload error does not stop the site.
            let _ = page.admin.app.reload().await;
            Ok(Err(vec![e.to_string()]))
        }
    }
}

fn put(path: &Path, text: Option<&str>) -> Result<(), AdminError> {
    let result = match text {
        Some(text) => files::write_atomic(path, text),
        None => match std::fs::remove_file(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        },
    };
    result.map_err(|e| AdminError::Internal(format!("{}: {e}", path.display())))
}
