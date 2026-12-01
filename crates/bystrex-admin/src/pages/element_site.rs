//! The element form opened from edit mode on the site: the `back`
//! address returns to the site page after saving; "Delete" deletes the element
//! and also returns to the page.

use axum::response::Response;

use super::iblock::IblockCtx;
use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls::enc;

/// The site page the form was opened from: only a path on this site.
pub(super) fn back(page: &Page<'_>) -> Option<String> {
    let back = page.req.query.get("back")?;
    let safe = back.starts_with('/')
        && !back.starts_with("//")
        && !back.contains('\\')
        && !back.chars().any(char::is_control);
    safe.then(|| back.to_owned())
}

/// Admin address with the same `back`, so the return survives "Apply".
pub(super) fn keep_back(page: &Page<'_>, url: String) -> String {
    match back(page) {
        Some(b) => format!("{url}&back={}", enc(&b)),
        None => url,
    }
}

/// Deleting an element from the form (`action=delete`).
pub(super) async fn delete(
    page: &Page<'_>,
    ib: &IblockCtx<'_>,
    id: Option<i64>,
) -> Result<Response, AdminError> {
    let id = id.ok_or(AdminError::NotFound)?;
    page.admin
        .app
        .delete_element(id)
        .await
        .map_err(AdminError::Internal)?;
    page.log("iblock", "element.delete", &ib.code, id, "delete")
        .await?;
    Ok(see_other(&back(page).unwrap_or_else(|| ib.list_url())))
}
