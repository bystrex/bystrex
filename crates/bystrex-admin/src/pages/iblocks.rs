//! The infoblock list of a type. An infoblock is the `schema/<code>.toml` file;
//! deletion removes the file and the infoblock data from the database.

use std::path::Path;

use axum::response::Response;
use bystrex_core::iblock_types;
use bystrex_core::schema_file::manual_path;
use bystrex_db::{groups, iblocks, schema_plan};

use super::schema_files::{self as sf, iblock_edit_url, iblocks_url, types_url};
use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls;
use crate::view::{Cell, Column, Field, Link, ListView, Row, RowAction};

/// The infoblock is described in the site's `schema/` (not in a module), so it can be changed in the admin.
pub(crate) fn own_file(file: &str) -> bool {
    file.starts_with("schema/")
}

async fn delete(page: &Page<'_>, code: &str) -> Result<Vec<String>, AdminError> {
    let project = &page.site.project;
    let Some(schema) = project.iblock(code) else {
        return Ok(vec![format!("Infoblock \"{code}\" not found.")]);
    };
    if !own_file(&schema.file) {
        return Ok(vec![format!(
            "Infoblock \"{code}\" is described in module {}: delete or disable the module.",
            schema.file
        )]);
    }
    let manual = manual_path(&project.root, code);
    let auto = project
        .root
        .join("schema")
        .join(format!("{code}.auto.toml"));
    let changes: [(&Path, Option<String>); 2] = [(&manual, None), (&auto, None)];
    if let Err(errors) = sf::save(page, &changes).await? {
        return Ok(errors);
    }
    schema_plan::remove_iblock_by_code(page.db, code, true).await?;
    page.log(
        "iblock",
        "iblock.delete",
        "iblock",
        code,
        &schema.header.name,
    )
    .await?;
    Ok(Vec::new())
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = sf::require(page, 'R').await? >= groups::FULL_MODULE;
    let type_id = page.req.query.text("type");
    let project = &page.site.project;
    let kind = project
        .all_iblock_types()
        .into_iter()
        .find(|t| t.id == type_id)
        .ok_or(AdminError::NotFound)?;
    let mut errors = Vec::new();
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        if let Some(code) = page.req.form.text("row_action").strip_prefix("delete:") {
            errors = delete(page, code).await?;
        }
        if errors.is_empty() {
            return Ok(see_other(&iblocks_url(&type_id)));
        }
    }
    let rows_db = iblocks::list(page.db).await?;
    let counts = iblocks::counts(page.db).await?;
    let find = page.req.query.text("find_name").to_lowercase();
    let rows = project
        .iblocks
        .iter()
        .filter(|s| iblock_types::type_of(s) == type_id)
        .filter(|s| find.is_empty() || s.header.name.to_lowercase().contains(&find))
        .map(|s| {
            let id = rows_db.iter().find(|r| r.code == s.code()).map(|r| r.id);
            let (elements, sections) = id
                .and_then(|id| counts.iter().find(|c| c.0 == id))
                .map_or((0, 0), |c| (c.1, c.2));
            let edit = iblock_edit_url(&type_id, id);
            let mut actions = vec![
                RowAction::link("Edit", edit.clone()),
                RowAction::link("Properties", format!("{edit}&tab=edit4")),
            ];
            if let Some(id) = id {
                actions.push(RowAction::link(
                    "Elements",
                    urls::element_list(id, &type_id),
                ));
            }
            if writable && own_file(&s.file) {
                actions.push(
                    RowAction::post("Delete", format!("delete:{}", s.code())).confirm(
                        "The infoblock, its sections and elements will be deleted. Continue?",
                    ),
                );
            }
            Row {
                id: s.code().to_owned(),
                cells: vec![
                    Cell::link(&s.header.name, edit.clone()),
                    Cell::text(s.header.url_list.clone().unwrap_or_default()),
                    Cell::text(s.header.url_element.clone().unwrap_or_default()),
                    Cell::num(elements),
                    Cell::num(sections),
                    Cell::text(s.code()),
                    Cell::text(&s.file),
                    Cell::num(id.unwrap_or(0)),
                ],
                actions,
                edit_url: Some(edit),
            }
        })
        .collect();
    let columns = [
        "Name",
        "Infoblock page URL",
        "Element page URL",
        "Elements",
        "Sections",
        "Symbolic code",
        "File",
        "ID",
    ]
    .iter()
    .map(|t| Column {
        title: (*t).into(),
        sort_url: None,
        sorted: None,
    })
    .collect();
    let mut buttons = vec![Link::new("Infoblock types", types_url())];
    if writable {
        buttons.insert(
            0,
            Link::new("Add infoblock", iblock_edit_url(&type_id, None)),
        );
    }
    let view = ListView {
        title: format!("Information blocks of type \"{}\"", kind.name),
        buttons,
        filter: vec![
            Field::new("text", "find_name", "Name").value(page.req.query.text("find_name"))
        ],
        filter_hidden: vec![
            crate::view::Choice::new("type", &type_id),
            crate::view::Choice::new("lang", "ru"),
        ],
        reset_url: iblocks_url(&type_id),
        columns,
        rows,
        errors,
        ..ListView::default()
    };
    page.list(&view).await
}
