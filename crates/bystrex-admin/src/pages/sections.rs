//! Infoblock section list: a tree level,
//! going into subsections, group actions. Deleting a section deletes subsections
//! and elements left without other sections, with element events.

use axum::response::Response;
use bystrex_core::schema::IblockSchema;
use bystrex_db::section_write;
use bystrex_db::sections;

use super::iblock::{self, IblockCtx};
use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls;
use crate::view::{Cell, Choice, Column, Link, ListView, Row, RowAction};

pub(crate) fn schema<'a>(ib: &IblockCtx<'a>) -> Result<&'a IblockSchema, AdminError> {
    ib.schema
        .ok_or_else(|| AdminError::Internal(format!("infoblock \"{}\" is not in schema/", ib.code)))
}

/// Deletes a section with its subtree. Returns errors from element deletion handlers.
pub(crate) async fn delete(
    page: &Page<'_>,
    ib: &IblockCtx<'_>,
    id: i64,
) -> Result<Vec<String>, AdminError> {
    let Some(row) = sections::by_id(page.db, id).await? else {
        return Ok(Vec::new());
    };
    if row.iblock_id != ib.id {
        return Err(AdminError::NotFound);
    }
    let tree = section_write::subtree(page.db, id).await?;
    let mut errors = Vec::new();
    for element in section_write::orphans(page.db, &tree).await? {
        if let Err(message) = page.admin.app.delete_element(element).await {
            errors.extend(
                crate::view::split_errors(&message)
                    .into_iter()
                    .map(|m| format!("Element {element}: {m}")),
            );
        }
    }
    if !errors.is_empty() {
        return Ok(errors);
    }
    let sites = page.site.project.config.site_dirs();
    section_write::delete(page.db, &tree, ib.id, schema(ib)?, &sites).await?;
    page.log("iblock", "section.delete", &ib.code, id, &row.name)
        .await?;
    Ok(Vec::new())
}

async fn apply(page: &Page<'_>, ib: &IblockCtx<'_>) -> Result<Vec<String>, AdminError> {
    let form = &page.req.form;
    let (action, ids): (String, Vec<i64>) = match form.get("row_action") {
        Some(row) => {
            let (action, id) = row.split_once(':').unwrap_or((row, ""));
            (action.to_owned(), id.parse().ok().into_iter().collect())
        }
        None => (
            form.text("action"),
            form.all("ID")
                .iter()
                .filter_map(|v| v.parse().ok())
                .collect(),
        ),
    };
    let mut errors = Vec::new();
    for id in ids {
        match action.as_str() {
            "activate" | "deactivate" => {
                let Some(row) = sections::by_id(page.db, id).await? else {
                    continue;
                };
                if row.iblock_id != ib.id {
                    continue;
                }
                set_active(page, ib, &row, action == "activate").await?;
            }
            "delete" => errors.extend(delete(page, ib, id).await?),
            _ => {}
        }
    }
    Ok(errors)
}

/// Activity through the common section write: addresses and log as when editing in the form.
async fn set_active(
    page: &Page<'_>,
    ib: &IblockCtx<'_>,
    row: &sections::SectionRow,
    active: bool,
) -> Result<(), AdminError> {
    let input = super::section_form::input_of(row);
    let input = section_write::SectionInput { active, ..input };
    let sites = page.site.project.config.site_dirs();
    if let Err(errors) =
        section_write::save(page.db, Some(row.id), &input, schema(ib)?, &sites).await?
    {
        return Err(AdminError::Internal(errors.join(" ")));
    }
    page.log("iblock", "section.update", &ib.code, row.id, &row.name)
        .await
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    let ib = iblock::load(page).await?;
    let parent = page
        .req
        .query
        .int("find_section_section")
        .filter(|p| *p > 0);
    let back = urls::section_list(ib.id, &ib.type_id, parent);
    let mut errors = Vec::new();
    if page.req.is_post() {
        if !ib.can_write() {
            return Err(AdminError::Forbidden);
        }
        errors = apply(page, &ib).await?;
        if errors.is_empty() {
            return Ok(see_other(&back));
        }
    }
    let counts = section_write::counts(page.db, ib.id).await?;
    let all = sections::tree(page.db, ib.id).await?;
    let rows = all
        .iter()
        .filter(|(s, _)| s.parent_id == parent)
        .map(|(s, _)| {
            let (elements, children) = counts
                .iter()
                .find(|c| c.0 == s.id)
                .map_or((0, 0), |c| (c.1, c.2));
            let edit = urls::section_edit(ib.id, &ib.type_id, Some(s.id));
            let inside = urls::section_list(ib.id, &ib.type_id, Some(s.id));
            let mut actions = vec![
                RowAction::link("Edit", edit.clone()),
                RowAction::link("Subsections", inside.clone()),
                RowAction::link(
                    "Elements",
                    format!("{}&find_section={}", ib.list_url(), s.id),
                ),
            ];
            if ib.can_write() {
                actions.push(if s.active {
                    RowAction::post("Deactivate", format!("deactivate:{}", s.id))
                } else {
                    RowAction::post("Activate", format!("activate:{}", s.id))
                });
                actions.push(RowAction::post("Delete", format!("delete:{}", s.id)).confirm(
                    "The section, its subsections and elements that have no other sections will be deleted. Continue?",
                ));
            }
            Row {
                id: s.id.to_string(),
                cells: vec![
                    Cell::link(&s.name, inside),
                    Cell::flag(s.active),
                    Cell::num(s.sort),
                    Cell::text(&s.code),
                    Cell::num(elements),
                    Cell::num(children),
                    Cell::num(s.id),
                ],
                actions,
                edit_url: Some(edit),
            }
        })
        .collect();
    let mut buttons = Vec::new();
    if ib.can_write() {
        let add = urls::section_edit(ib.id, &ib.type_id, None);
        let add = match parent {
            Some(p) => format!("{add}&IBLOCK_SECTION_ID={p}"),
            None => add,
        };
        buttons.push(Link::new("Add section", add));
    }
    if let Some(p) = parent {
        let up = sections::by_id(page.db, p).await?.and_then(|s| s.parent_id);
        buttons.push(Link::new(
            "Up one level",
            urls::section_list(ib.id, &ib.type_id, up),
        ));
    }
    buttons.push(Link::new("Elements", ib.list_url()));
    let title = match parent.and_then(|p| all.iter().find(|(s, _)| s.id == p)) {
        Some((s, _)) => format!("{}: section \"{}\"", ib.name, s.name),
        None => format!("{}: sections", ib.name),
    };
    let columns = [
        "Name",
        "Active",
        "Sort",
        "Symbolic code",
        "Elements",
        "Subsections",
        "ID",
    ]
    .iter()
    .map(|t| Column {
        title: (*t).into(),
        sort_url: None,
        sorted: None,
    })
    .collect();
    let view = ListView {
        title,
        buttons,
        columns,
        rows,
        actions: if ib.can_write() {
            vec![
                Choice::new("activate", "activate"),
                Choice::new("deactivate", "deactivate"),
                Choice::new("delete", "delete"),
            ]
        } else {
            Vec::new()
        },
        reset_url: back,
        errors,
        ..ListView::default()
    };
    page.list(&view).await
}
