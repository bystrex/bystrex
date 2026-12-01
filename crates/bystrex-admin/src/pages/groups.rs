//! User group list.

use axum::response::Response;
use bystrex_db::groups::{self, GroupInput};

use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls;
use crate::view::{Cell, Choice, Column, Link, ListView, Row, RowAction};

const COLUMNS: &[&str] = &[
    "Modified",
    "Active",
    "Sort",
    "Name",
    "Description",
    "Users",
    "ID",
];

pub(crate) fn edit_url(id: i64) -> String {
    format!("{}?ID={id}", urls::page("group_edit.php"))
}

async fn apply(page: &Page<'_>) -> Result<Vec<String>, AdminError> {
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
        let Some(group) = groups::by_id(page.db, id).await? else {
            continue;
        };
        let system = id == groups::ADMINS || id == groups::EVERYONE;
        match action.as_str() {
            "activate" | "deactivate" => {
                if system && action == "deactivate" {
                    errors.push(format!(
                        "The system group \"{}\" cannot be deactivated.",
                        group.name
                    ));
                    continue;
                }
                let input = GroupInput {
                    code: group.code.clone(),
                    name: group.name.clone(),
                    description: group.description.clone(),
                    active: action == "activate",
                    sort: group.sort,
                };
                groups::save(page.db, Some(id), &input).await?;
                page.log("main", "group.update", "group", id, &action)
                    .await?;
            }
            "delete" => {
                if system {
                    errors.push(format!(
                        "The system group \"{}\" cannot be deleted.",
                        group.name
                    ));
                    continue;
                }
                groups::delete(page.db, id).await?;
                page.log("main", "group.delete", "group", id, &group.name)
                    .await?;
            }
            _ => {}
        }
    }
    Ok(errors)
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    let letter = page.require_main('R').await?;
    let writable = letter >= groups::FULL_MODULE;
    let mut errors = Vec::new();
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        errors = apply(page).await?;
        if errors.is_empty() {
            return Ok(see_other(&page.req.url()));
        }
    }
    let rows = groups::list(page.db)
        .await?
        .into_iter()
        .map(|g| {
            let edit = edit_url(g.id);
            let system = g.id == groups::ADMINS || g.id == groups::EVERYONE;
            let mut actions = vec![RowAction::link("Edit", edit.clone())];
            if writable && !system {
                actions.push(if g.active {
                    RowAction::post("Deactivate", format!("deactivate:{}", g.id))
                } else {
                    RowAction::post("Activate", format!("activate:{}", g.id))
                });
                actions.push(
                    RowAction::post("Delete", format!("delete:{}", g.id))
                        .confirm("Delete the group? Users stay but lose its permissions."),
                );
            }
            Row {
                id: g.id.to_string(),
                cells: vec![
                    Cell::text(g.updated_at),
                    Cell::flag(g.active),
                    Cell::num(g.sort),
                    Cell::link(g.name, edit.clone()),
                    Cell::text(g.description),
                    Cell::link(
                        g.users.to_string(),
                        format!("{}?find_group={}", urls::page("user_admin.php"), g.id),
                    ),
                    Cell::num(g.id),
                ],
                actions,
                edit_url: Some(edit),
            }
        })
        .collect();
    let view = ListView {
        title: "User groups".into(),
        buttons: if writable {
            vec![Link::new("Add group", urls::page("group_edit.php"))]
        } else {
            Vec::new()
        },
        columns: COLUMNS
            .iter()
            .map(|t| Column {
                title: (*t).into(),
                sort_url: None,
                sorted: None,
            })
            .collect(),
        rows,
        actions: if writable {
            vec![
                Choice::new("activate", "activate"),
                Choice::new("deactivate", "deactivate"),
                Choice::new("delete", "delete"),
            ]
        } else {
            Vec::new()
        },
        errors,
        ..ListView::default()
    };
    page.list(&view).await
}
