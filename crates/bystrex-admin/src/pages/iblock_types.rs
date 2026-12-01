//! Infoblock types: list and form. Types are stored in
//! `settings/iblock_types.toml`; a type referenced by infoblocks but missing
//! from the file is shown with its code instead of a name and is written on the first save.

use axum::response::Response;
use bystrex_core::iblock_types::{self, IblockType};
use bystrex_core::schema::is_code;
use bystrex_db::groups;

use super::schema_files::{self as sf, iblocks_url, type_edit_url, types_url};
use super::Page;
use crate::error::AdminError;
use crate::params::Params;
use crate::see_other;
use crate::view::{Cell, Column, Field, FormView, Link, ListView, Row, RowAction, Tab};

fn column(title: &str) -> Column {
    Column {
        title: title.into(),
        sort_url: None,
        sorted: None,
    }
}

/// Saves the declared types: file, check, site reload.
async fn write_types(page: &Page<'_>, types: &[IblockType]) -> Result<Vec<String>, AdminError> {
    let text = iblock_types::to_toml(types).map_err(|e| AdminError::Internal(e.to_string()))?;
    let path = iblock_types::path(&page.site.project.root);
    Ok(match sf::save(page, &[(&path, Some(text))]).await? {
        Ok(_) => Vec::new(),
        Err(errors) => errors,
    })
}

pub(crate) async fn list(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = sf::require(page, 'R').await? >= groups::FULL_MODULE;
    let project = &page.site.project;
    let mut errors = Vec::new();
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        let row = page.req.form.text("row_action");
        if let Some(id) = row.strip_prefix("delete:") {
            if project
                .iblocks
                .iter()
                .any(|s| iblock_types::type_of(s) == id)
            {
                errors.push(format!(
                    "Type \"{id}\" has infoblocks: delete or move them first."
                ));
            } else {
                let mut types = project.iblock_types.clone();
                types.retain(|t| t.id != id);
                errors = write_types(page, &types).await?;
                if errors.is_empty() {
                    page.log("iblock", "iblock_type.delete", "iblock_type", id, id)
                        .await?;
                }
            }
        }
        if errors.is_empty() {
            return Ok(see_other(&types_url()));
        }
    }
    let find = page.req.query.text("find_id");
    let rows = project
        .all_iblock_types()
        .into_iter()
        .filter(|t| find.is_empty() || t.id.contains(&find))
        .map(|t| {
            let edit = type_edit_url(Some(&t.id));
            let count = project
                .iblocks
                .iter()
                .filter(|s| iblock_types::type_of(s) == t.id)
                .count();
            let mut actions = vec![
                RowAction::link("Edit", edit.clone()),
                RowAction::link("Information blocks", iblocks_url(&t.id)),
            ];
            if writable && count == 0 {
                actions.push(
                    RowAction::post("Delete", format!("delete:{}", t.id))
                        .confirm("Delete the infoblock type?"),
                );
            }
            Row {
                id: t.id.clone(),
                cells: vec![
                    Cell::link(t.name, edit.clone()),
                    Cell::num(i64::from(t.sort)),
                    Cell::flag(t.sections),
                    Cell::link(count.to_string(), iblocks_url(&t.id)),
                    Cell::text(t.id),
                ],
                actions,
                edit_url: Some(edit),
            }
        })
        .collect();
    let view = ListView {
        title: "Information block types".into(),
        buttons: if writable {
            vec![Link::new("Add a new type", type_edit_url(None))]
        } else {
            Vec::new()
        },
        filter: vec![Field::new("text", "find_id", "Type ID").value(find)],
        reset_url: types_url(),
        columns: ["Name", "Sort", "Has sections", "Infoblocks", "ID"]
            .iter()
            .map(|t| column(t))
            .collect(),
        rows,
        errors,
        ..ListView::default()
    };
    page.list(&view).await
}

fn from_form(form: &Params, id: String) -> IblockType {
    let text = |key: &str| Some(form.text(key)).filter(|v| !v.is_empty());
    IblockType {
        id,
        name: form.text("NAME"),
        sort: form
            .int("SORT")
            .and_then(|s| u32::try_from(s).ok())
            .unwrap_or(iblock_types::DEFAULT_SORT),
        sections: form.flag("SECTIONS"),
        sections_name: text("SECTIONS_NAME"),
        elements_name: text("ELEMENTS_NAME"),
    }
}

fn view(t: &IblockType, existing: bool, errors: Vec<String>, saved: bool) -> FormView {
    let id_field = if existing {
        Field::readonly("ID", &t.id)
    } else {
        Field::new("text", "ID", "ID")
            .value(&t.id)
            .required(true)
            .hint("ASCII letters, digits and _; set once")
    };
    let main = vec![
        id_field,
        Field::new(
            "checkbox",
            "SECTIONS",
            "Use a tree classifier of elements by sections",
        )
        .checked(t.sections),
        Field::new("number", "SORT", "Sort").value(t.sort.to_string()),
    ];
    let names = vec![
        Field::new("text", "NAME", "Name")
            .value(&t.name)
            .required(true),
        Field::new("text", "SECTIONS_NAME", "Sections")
            .value(t.sections_name.clone().unwrap_or_default())
            .hint("\"Sections\" by default"),
        Field::new("text", "ELEMENTS_NAME", "Elements")
            .value(t.elements_name.clone().unwrap_or_default())
            .hint("\"Elements\" by default"),
    ];
    FormView {
        title: if existing {
            format!("Information block type \"{}\"", t.name)
        } else {
            "New information block type".into()
        },
        tabs: vec![
            Tab::new("edit1", "Main", main),
            Tab::new("edit2", "Additional", names),
        ],
        errors,
        notice: saved.then(|| "Changes saved.".into()),
        links: vec![Link::new("Type list", types_url())],
        back_url: types_url(),
        active_tab: "edit1".into(),
        ..FormView::default()
    }
}

pub(crate) async fn edit(page: &Page<'_>) -> Result<Response, AdminError> {
    let letter = sf::require(page, 'R').await?;
    let project = &page.site.project;
    let id = page.req.query.get("ID").map(str::to_owned);
    let current = match &id {
        Some(id) => Some(
            project
                .all_iblock_types()
                .into_iter()
                .find(|t| &t.id == id)
                .ok_or(AdminError::NotFound)?,
        ),
        None => None,
    };
    let saved = page.req.query.get("saved") == Some("Y");
    if !page.req.is_post() {
        let t = current.clone().unwrap_or_else(|| IblockType {
            name: String::new(),
            ..IblockType::implicit("")
        });
        return page
            .form(&view(&t, current.is_some(), Vec::new(), saved))
            .await;
    }
    if letter < groups::FULL_MODULE {
        return Err(AdminError::Forbidden);
    }
    let form = &page.req.form;
    let new_id = id.clone().unwrap_or_else(|| form.text("ID"));
    let t = from_form(form, new_id.clone());
    let mut errors = Vec::new();
    if !is_code(&t.id) {
        errors.push(
            "Type ID: ASCII letters, digits and _ are allowed, not starting with a digit.".into(),
        );
    } else if current.is_none() && project.all_iblock_types().iter().any(|o| o.id == t.id) {
        errors.push(format!("A type with ID \"{}\" already exists.", t.id));
    }
    if t.name.is_empty() {
        errors.push("The name is not filled in.".into());
    }
    if errors.is_empty() {
        let mut types = project.iblock_types.clone();
        match types.iter_mut().find(|o| o.id == t.id) {
            Some(slot) => *slot = t.clone(),
            None => types.push(t.clone()),
        }
        errors = write_types(page, &types).await?;
    }
    if !errors.is_empty() {
        return page.form(&view(&t, current.is_some(), errors, false)).await;
    }
    let action = if current.is_some() {
        "iblock_type.update"
    } else {
        "iblock_type.add"
    };
    page.log("iblock", action, "iblock_type", &t.id, &t.name)
        .await?;
    let to = if form.has("apply") {
        format!("{}&saved=Y", type_edit_url(Some(&t.id)))
    } else {
        types_url()
    };
    Ok(see_other(&to))
}
