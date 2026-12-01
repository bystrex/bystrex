//! Media library collections (`fileman_medialib_collections.php`,
//! `fileman_medialib_collection_edit.php`): the collection tree with file counts.
//! Deleting a collection does not delete files: they stay outside collections.

use axum::response::Response;
use bystrex_db::media::{self, CollectionInput, Query};
use bystrex_db::{groups, DbError};

use super::medialib::{collection_choices, list_url as files_url, require, MODULE};
use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls;
use crate::view::{Cell, Column, Field, FormView, Link, ListView, Row, RowAction, Tab};

pub(crate) fn list_url() -> String {
    format!("{}?lang=ru", urls::page("fileman_medialib_collections.php"))
}

fn edit_url(id: Option<i64>) -> String {
    let base = format!(
        "{}?lang=ru",
        urls::page("fileman_medialib_collection_edit.php")
    );
    match id {
        Some(id) => format!("{base}&ID={id}"),
        None => base,
    }
}

pub(crate) async fn list(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = require(page, 'R').await? >= groups::FULL_MODULE;
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        let action = page.req.form.text("row_action");
        if let Some(id) = action.strip_prefix("delete:").and_then(|i| i.parse().ok()) {
            if let Some(c) = media::collection(page.db, id).await? {
                media::delete_collection(page.db, id).await?;
                page.log(
                    MODULE,
                    "media.collection.delete",
                    "media_collection",
                    id,
                    &c.name,
                )
                .await?;
            }
        }
        return Ok(see_other(&list_url()));
    }
    let mut rows = Vec::new();
    for (c, depth) in media::collections(page.db).await? {
        let edit = edit_url(Some(c.id));
        let files = media::count(
            page.db,
            &Query {
                collection: Some(Some(c.id)),
                ..Query::default()
            },
        )
        .await?;
        let mut actions = vec![
            RowAction::link("Files", files_url(Some(c.id))),
            RowAction::link("Edit", edit.clone()),
        ];
        if writable {
            actions.push(
                RowAction::post("Delete", format!("delete:{}", c.id)).confirm(
                    "Delete the collection and nested ones? Files will stay outside collections.",
                ),
            );
        }
        rows.push(Row {
            id: c.id.to_string(),
            cells: vec![
                Cell::num(c.id),
                Cell::link(
                    format!("{}{}", "· ".repeat(depth), c.name),
                    files_url(Some(c.id)),
                ),
                Cell::num(files),
                Cell::num(c.sort),
                Cell::text(c.description),
            ],
            actions,
            edit_url: Some(edit),
        });
    }
    let mut buttons = Vec::new();
    if writable {
        buttons.push(Link::new("Add collection", edit_url(None)));
    }
    buttons.push(Link::new("All files", files_url(None)));
    let view = ListView {
        title: "Media library collections".into(),
        buttons,
        columns: ["ID", "Name", "Files", "Sort", "Description"]
            .iter()
            .map(|t| Column {
                title: (*t).into(),
                sort_url: None,
                sorted: None,
            })
            .collect(),
        rows,
        ..ListView::default()
    };
    page.list(&view).await
}

pub(crate) async fn edit(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = require(page, 'R').await? >= groups::FULL_MODULE;
    let id = page.req.query.int("ID");
    let current = match id {
        Some(id) => Some(
            media::collection(page.db, id)
                .await?
                .ok_or(AdminError::NotFound)?,
        ),
        None => None,
    };
    let mut input = current.map_or(
        CollectionInput {
            sort: 500,
            ..CollectionInput::default()
        },
        |c| CollectionInput {
            parent_id: c.parent_id,
            name: c.name,
            description: c.description,
            sort: c.sort,
        },
    );
    let mut errors = Vec::new();
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        let form = &page.req.form;
        input = CollectionInput {
            parent_id: form.text("PARENT_ID").parse().ok(),
            name: form.text("NAME"),
            description: form.text("DESCRIPTION"),
            sort: form.int("SORT").unwrap_or(500),
        };
        match media::save_collection(page.db, id, &input).await {
            Ok(saved) => {
                let action = if id.is_some() {
                    "media.collection.update"
                } else {
                    "media.collection.add"
                };
                page.log(MODULE, action, "media_collection", saved, &input.name)
                    .await?;
                let to = if form.has("apply") {
                    format!("{}&saved=Y", edit_url(Some(saved)))
                } else {
                    list_url()
                };
                return Ok(see_other(&to));
            }
            Err(DbError::InvalidArgument(message)) => errors.push(message),
            Err(other) => return Err(other.into()),
        }
    } else if !writable {
        errors.push("Insufficient permissions to edit.".into());
    }
    let parents = collection_choices(page)
        .await?
        .into_iter()
        .filter(|c| Some(c.value.as_str()) != id.map(|i| i.to_string()).as_deref())
        .collect();
    let fields = vec![
        Field::new("text", "NAME", "Name")
            .value(&input.name)
            .required(true),
        Field::new("select", "PARENT_ID", "Parent collection")
            .options(parents)
            .empty("(top level)")
            .value(input.parent_id.map(|p| p.to_string()).unwrap_or_default()),
        Field::new("number", "SORT", "Sort").value(input.sort.to_string()),
        Field::new("textarea", "DESCRIPTION", "Description").value(&input.description),
    ];
    page.form(&FormView {
        title: match id {
            Some(id) => format!("Collection #{id}"),
            None => "New collection".into(),
        },
        tabs: vec![Tab::new("edit1", "Collection", fields)],
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        links: vec![Link::new("Collections", list_url())],
        back_url: list_url(),
        active_tab: "edit1".into(),
        ..FormView::default()
    })
    .await
}
