//! Group actions and row actions of the element list:
//! activity, moving and linking to a section, symbolic code, deletion. Changes
//! go through a write with events, only for elements of this infoblock.

use bystrex_core::translit::CodeSettings;
use bystrex_db::elements;
use bystrex_db::getlist::{self, ListParams};
use serde_json::{json, Map, Value};

use super::elements::filter;
use super::iblock::{self, IblockCtx};
use super::Page;
use crate::error::AdminError;

async fn ids_matching(page: &Page<'_>, filter: Map<String, Value>) -> Result<Vec<i64>, AdminError> {
    let params = ListParams {
        filter,
        select: vec!["ID".into()],
        order: Some(json!({"ID": "ASC"})),
        ..ListParams::default()
    };
    let rows = getlist::list(page.db, &params).await?.rows;
    Ok(rows
        .iter()
        .filter_map(|r| iblock::text(r, "ID").parse().ok())
        .collect())
}

/// Infoblock code settings; without them, the default symbolic code profile.
pub(super) fn code_settings(ib: &IblockCtx<'_>) -> CodeSettings {
    ib.schema
        .and_then(|s| s.header.code_translit.clone())
        .unwrap_or_default()
}

/// A group action or a row action. Returns errors per element.
pub(super) async fn apply(page: &Page<'_>, ib: &IblockCtx<'_>) -> Result<Vec<String>, AdminError> {
    let form = &page.req.form;
    let (action, ids): (String, Vec<i64>) = if let Some(row) = form.get("row_action") {
        let (action, id) = row.split_once(':').unwrap_or((row, ""));
        (action.to_owned(), id.parse().ok().into_iter().collect())
    } else {
        let action = form.text("action");
        let f = filter(ib, &page.req.query);
        if form.flag("action_target") {
            // "For all": all elements under the current filter, on all pages.
            (action, ids_matching(page, f).await?)
        } else {
            let chosen: Vec<i64> = form
                .all("ID")
                .iter()
                .filter_map(|v| v.parse().ok())
                .collect();
            (action, chosen)
        }
    };
    // Only elements of this infoblock: the permission was checked for it.
    let mut only = Map::new();
    only.insert("IBLOCK_ID".into(), json!(ib.id));
    only.insert("ID".into(), json!(ids));
    // An empty list in the filter would mean "all elements": it is not passed.
    let ids = if ids.is_empty() {
        ids
    } else {
        ids_matching(page, only).await?
    };
    if !ib.can_write() && !ids.is_empty() {
        return Err(AdminError::Forbidden);
    }
    let mut errors = Vec::new();
    for id in ids {
        let result = match action.as_str() {
            "activate" | "deactivate" => {
                let flag = if action == "activate" { "Y" } else { "N" };
                let mut fields = Map::new();
                fields.insert("ACTIVE".into(), json!(flag));
                page.admin
                    .app
                    .save_element(Some(id), fields)
                    .await
                    .map(|_| "element.update")
            }
            "section" => match form.int("section_to") {
                Some(to) => {
                    let mut fields = Map::new();
                    let to = if to > 0 { json!([to]) } else { json!([]) };
                    fields.insert("IBLOCK_SECTION".into(), to);
                    page.admin
                        .app
                        .save_element(Some(id), fields)
                        .await
                        .map(|_| "element.update")
                }
                None => Err("No section selected.".to_owned()),
            },
            // One more section in addition to the previous ones; the main one does not change.
            "section_add" => match form.int("section_to").filter(|to| *to > 0) {
                Some(to) => {
                    let mut ids = elements::section_ids(page.db, id).await?;
                    if !ids.contains(&to) {
                        ids.push(to);
                    }
                    let mut fields = Map::new();
                    fields.insert("IBLOCK_SECTION".into(), json!(ids));
                    page.admin
                        .app
                        .save_element(Some(id), fields)
                        .await
                        .map(|_| "element.update")
                }
                None => Err("No section selected.".to_owned()),
            },
            // The code again from the name; a taken code is a write error.
            "code" => {
                let name = elements::by_id(page.db, id)
                    .await?
                    .map(|e| e.name)
                    .unwrap_or_default();
                let mut fields = Map::new();
                fields.insert("CODE".into(), json!(code_settings(ib).code(&name)));
                page.admin
                    .app
                    .save_element(Some(id), fields)
                    .await
                    .map(|_| "element.update")
            }
            "delete" => page
                .admin
                .app
                .delete_element(id)
                .await
                .map(|()| "element.delete"),
            _ => continue,
        };
        match result {
            Ok(logged) => {
                page.log("iblock", logged, &ib.code, id, action.as_str())
                    .await?
            }
            Err(message) => {
                for line in crate::view::split_errors(&message) {
                    errors.push(format!("Element {id}: {line}"));
                }
            }
        }
    }
    Ok(errors)
}
