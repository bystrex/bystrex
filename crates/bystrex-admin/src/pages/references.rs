//! "Content → Reference tables" (the equivalent of Highload blocks):
//! the reference table list (`highloadblock_index.php`) and a reference table's records
//! (`highloadblock_rows_list.php`). Reference table fields are described in
//! `schema/<code>.toml`, records are stored in the database.

use axum::response::Response;
use bystrex_core::schema::ReferenceSchema;
use bystrex_db::{groups, references};

use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls;
use crate::view::{Cell, Column, Link, ListView, Pager, Row, RowAction};

pub(crate) const MODULE: &str = "highloadblock";

/// Records per list page.
const PAGE_SIZE: u64 = 50;

/// Reference tables module permission of at least `need`; returns the one in effect.
pub(crate) async fn require(page: &Page<'_>, need: char) -> Result<char, AdminError> {
    let have = groups::module_letter(page.db, &page.viewer.groups, MODULE).await?;
    if have < need {
        return Err(AdminError::Forbidden);
    }
    Ok(have)
}

pub(crate) fn index_url() -> String {
    format!("{}?lang=ru", urls::page("highloadblock_index.php"))
}

pub(crate) fn rows_url(code: &str) -> String {
    format!(
        "{}?ENTITY_ID={}&lang=ru",
        urls::page("highloadblock_rows_list.php"),
        urls::enc(code)
    )
}

pub(super) fn edit_url(code: &str, id: Option<i64>) -> String {
    let base = format!(
        "{}?ENTITY_ID={}&lang=ru",
        urls::page("highloadblock_row_edit.php"),
        urls::enc(code)
    );
    match id {
        Some(id) => format!("{base}&ID={id}"),
        None => base,
    }
}

/// The reference table from the request's `ENTITY_ID`; unknown means "not found".
pub(super) fn reference<'a>(page: &Page<'a>) -> Result<&'a ReferenceSchema, AdminError> {
    let code = page.req.query.get("ENTITY_ID").unwrap_or_default();
    page.site
        .project
        .references
        .iter()
        .find(|r| r.code == code)
        .ok_or(AdminError::NotFound)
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

pub(crate) async fn index(page: &Page<'_>) -> Result<Response, AdminError> {
    require(page, 'R').await?;
    let mut rows = Vec::new();
    for r in &page.site.project.references {
        let url = rows_url(&r.code);
        let fields: Vec<&str> = r.properties.iter().map(|p| p.code.as_str()).collect();
        rows.push(Row {
            id: r.code.clone(),
            cells: vec![
                Cell::link(&r.name, url.clone()),
                Cell::text(&r.code),
                Cell::num(references::count(page.db, &r.code).await?),
                Cell::text(fields.join(", ")),
            ],
            actions: vec![RowAction::link("Records", url.clone())],
            edit_url: Some(url),
        });
    }
    let view = ListView {
        title: "Reference tables".into(),
        columns: columns(&["Name", "Code (table)", "Records", "Entity fields"]),
        rows,
        notice: Some(
            "Reference table fields are described in schema/<code>.toml: add a [[property]] and the field appears in the record form."
                .into(),
        ),
        ..ListView::default()
    };
    page.list(&view).await
}

pub(crate) async fn rows(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = require(page, 'R').await? >= groups::FULL_MODULE;
    let reference = reference(page)?;
    let code = reference.code.as_str();
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        let action = page.req.form.text("row_action");
        if let Some(id) = action.strip_prefix("delete:").and_then(|i| i.parse().ok()) {
            if let Some(item) = references::get(page.db, id)
                .await?
                .filter(|i| i.reference == code)
            {
                references::delete(page.db, code, id).await?;
                page.log(
                    MODULE,
                    "reference_item.delete",
                    "reference_item",
                    id,
                    &item.xml_id,
                )
                .await?;
            }
        }
        return Ok(see_other(&rows_url(code)));
    }
    let total = u64::try_from(references::count(page.db, code).await?).unwrap_or(0);
    let pager = Pager::new(
        page.req
            .query
            .int("PAGEN_1")
            .and_then(|p| u64::try_from(p).ok())
            .unwrap_or(1),
        PAGE_SIZE,
        total,
        |n| format!("{}&PAGEN_1={n}", rows_url(code)),
    );
    let offset = i64::try_from((pager.page - 1) * PAGE_SIZE).unwrap_or(0);
    let items = references::list(page.db, code, PAGE_SIZE as i64, offset).await?;
    let rows = items
        .into_iter()
        .map(|item| {
            let edit = edit_url(code, Some(item.id));
            let mut actions = vec![RowAction::link("Edit", edit.clone())];
            if writable {
                actions.push(
                    RowAction::post("Delete", format!("delete:{}", item.id))
                        .confirm("Delete the record?"),
                );
            }
            Row {
                id: item.id.to_string(),
                cells: vec![
                    Cell::link(item.id.to_string(), edit.clone()),
                    Cell::link(&item.name, edit.clone()),
                    Cell::text(&item.xml_id),
                    Cell::num(item.sort),
                ],
                actions,
                edit_url: Some(edit),
            }
        })
        .collect();
    let view = ListView {
        title: format!("Reference table \"{}\": records", reference.name),
        buttons: if writable {
            vec![
                Link::new("Add record", edit_url(code, None)),
                Link::new("Reference tables", index_url()),
            ]
        } else {
            vec![Link::new("Reference tables", index_url())]
        },
        columns: columns(&["ID", "Name", "External code", "Sort"]),
        rows,
        pager: Some(pager),
        ..ListView::default()
    };
    page.list(&view).await
}
