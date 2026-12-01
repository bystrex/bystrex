//! "Services → Web forms": the form list (`form_list.php`),
//! results (`form_result_list.php`) and viewing a result
//! (`form_result_view.php`). The form description is the `forms/<code>.toml` file,
//! results are in the database. Permissions are the `form` module: R to view, W to change.

use axum::response::Response;
use bystrex_core::forms::{self as core_forms, event_code, FieldKind};
use bystrex_db::{forms, groups, mail};
use serde_json::Value;

use super::schema_files as sf;
use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls::{self, enc};
use crate::view::{Cell, Column, Field, FormView, Link, ListView, Row, RowAction, Tab};

/// "Web forms" permission module.
pub(crate) const MODULE: &str = "form";
/// How many recent results the list shows.
const SHOWN: u32 = 200;
/// How many form fields are shown as columns in the results list.
const COLUMNS: usize = 4;

pub(crate) async fn require(page: &Page<'_>, need: char) -> Result<char, AdminError> {
    let have = groups::module_letter(page.db, &page.viewer.groups, MODULE).await?;
    if have < need {
        return Err(AdminError::Forbidden);
    }
    Ok(have)
}

pub(crate) fn list_url() -> String {
    format!("{}?lang=ru", urls::page("form_list.php"))
}

pub(crate) fn edit_url(code: Option<&str>) -> String {
    match code {
        Some(code) => format!(
            "{}?lang=ru&WEB_FORM_ID={}",
            urls::page("form_edit.php"),
            enc(code)
        ),
        None => format!("{}?lang=ru", urls::page("form_edit.php")),
    }
}

pub(crate) fn results_url(code: &str) -> String {
    format!(
        "{}?lang=ru&WEB_FORM_ID={}",
        urls::page("form_result_list.php"),
        enc(code)
    )
}

fn result_url(id: i64) -> String {
    format!(
        "{}?lang=ru&RESULT_ID={id}",
        urls::page("form_result_view.php")
    )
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

/// A result field value for people: a checkbox is "yes", a list is comma-separated.
fn shown(kind: Option<FieldKind>, value: Option<&Value>) -> String {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", "),
        Some(Value::String(s)) if kind == Some(FieldKind::Checkbox) && s == "Y" => "yes".into(),
        Some(Value::String(s)) if kind == Some(FieldKind::Checkbox) && s == "N" => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

pub(crate) async fn list(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = require(page, 'R').await? >= groups::FULL_MODULE;
    let project = &page.site.project;
    let mut errors = Vec::new();
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        let action = page.req.form.text("row_action");
        if let Some(code) = action.strip_prefix("delete:") {
            if !project.forms.contains_key(code) {
                return Err(AdminError::NotFound);
            }
            let path = project
                .root
                .join(core_forms::DIR)
                .join(format!("{code}.toml"));
            match sf::save(page, &[(&path, None)]).await? {
                Ok(_) => {
                    let removed = forms::delete_all(page.db, code).await?;
                    page.log(
                        MODULE,
                        "form.delete",
                        "form",
                        code,
                        &format!("results: {removed}"),
                    )
                    .await?;
                    return Ok(see_other(&list_url()));
                }
                Err(found) => errors = found,
            }
        }
    }
    let mut rows = Vec::new();
    for (code, form) in &project.forms {
        let edit = edit_url(Some(code));
        let mut actions = vec![
            RowAction::link("Edit", edit.clone()),
            RowAction::link("Results", results_url(code)),
        ];
        if writable {
            actions.push(
                RowAction::post("Delete", format!("delete:{code}"))
                    .confirm("Delete the form with all its results?"),
            );
        }
        rows.push(Row {
            id: code.clone(),
            cells: vec![
                Cell::link(code, edit.clone()),
                Cell::link(&form.name, edit.clone()),
                Cell::num(i64::try_from(form.fields.len()).unwrap_or(0)),
                Cell::link(
                    forms::count(page.db, code).await?.to_string(),
                    results_url(code),
                ),
                Cell::text(event_code(code)),
            ],
            actions,
            edit_url: Some(edit),
        });
    }
    let view = ListView {
        title: "Web forms".into(),
        buttons: if writable {
            vec![Link::new("Add form", edit_url(None))]
        } else {
            Vec::new()
        },
        columns: columns(&["Code", "Name", "Fields", "Results", "Mail event"]),
        rows,
        errors,
        notice: Some(format!(
            "Forms are files {}/<code>.toml; on a page: {{{{ block(\"bx:form\", name=\"<code>\") }}}}",
            core_forms::DIR
        )),
        ..ListView::default()
    };
    page.list(&view).await
}

pub(crate) async fn results(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = require(page, 'R').await? >= groups::FULL_MODULE;
    let code = page.req.query.text("WEB_FORM_ID");
    let form = page
        .site
        .project
        .forms
        .get(&code)
        .ok_or(AdminError::NotFound)?;
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        let action = page.req.form.text("row_action");
        if let Some(id) = action.strip_prefix("delete:").and_then(|i| i.parse().ok()) {
            let owned = forms::get(page.db, id)
                .await?
                .is_some_and(|r| r.form_code == code);
            if owned && forms::delete(page.db, id).await? {
                page.log(MODULE, "form.result.delete", "form_result", id, &code)
                    .await?;
            }
        }
        return Ok(see_other(&results_url(&code)));
    }
    let visible: Vec<_> = form
        .fields
        .iter()
        .filter(|f| f.kind != FieldKind::Hidden)
        .take(COLUMNS)
        .collect();
    let rows = forms::list(page.db, &code, SHOWN, 0)
        .await?
        .into_iter()
        .map(|r| {
            let view = result_url(r.id);
            let values = r.fields();
            let mut cells = vec![
                Cell::link(r.id.to_string(), view.clone()),
                Cell::text(&r.created_at),
            ];
            for f in &visible {
                cells.push(Cell::text(shown(Some(f.kind), values.get(&f.code))));
            }
            let mut actions = vec![RowAction::link("View", view.clone())];
            if writable {
                actions.push(
                    RowAction::post("Delete", format!("delete:{}", r.id))
                        .confirm("Delete the result?"),
                );
            }
            Row {
                id: r.id.to_string(),
                cells,
                actions,
                edit_url: Some(view),
            }
        })
        .collect();
    let mut titles = vec!["ID", "Date (UTC)"];
    titles.extend(visible.iter().map(|f| f.title.as_str()));
    let total = forms::count(page.db, &code).await?;
    let view = ListView {
        title: format!("Results of form \"{}\"", form.name),
        buttons: vec![
            Link::new("Form settings", edit_url(Some(&code))),
            Link::new(
                "Mail templates",
                super::mail_templates::list_url(mail::Kind::Email, Some(&event_code(&code))),
            ),
        ],
        columns: columns(&titles),
        rows,
        notice: (total > i64::from(SHOWN)).then(|| format!("Showing the last {SHOWN} of {total}.")),
        ..ListView::default()
    };
    page.list(&view).await
}

pub(crate) async fn result(page: &Page<'_>) -> Result<Response, AdminError> {
    require(page, 'R').await?;
    let id = page
        .req
        .query
        .int("RESULT_ID")
        .ok_or(AdminError::NotFound)?;
    let row = forms::get(page.db, id).await?.ok_or(AdminError::NotFound)?;
    let form = page.site.project.forms.get(&row.form_code);
    let values = row.fields();
    let mut fields = vec![
        Field::readonly(
            "Form",
            form.map_or(row.form_code.clone(), |f| f.name.clone()),
        ),
        Field::readonly("Date (UTC)", &row.created_at),
    ];
    // Fields from the form description, then values of fields no longer in it.
    let described = form.map(|f| f.fields.as_slice()).unwrap_or_default();
    for f in described {
        fields.push(Field::readonly(
            &f.title,
            shown(Some(f.kind), values.get(&f.code)),
        ));
    }
    for (key, value) in values
        .iter()
        .filter(|(k, _)| !described.iter().any(|f| &f.code == *k))
    {
        fields.push(Field::readonly(key, shown(None, Some(value))));
    }
    let back = results_url(&row.form_code);
    page.form(&FormView {
        title: format!("Result #{id}"),
        tabs: vec![Tab::new("edit1", "Result", fields)],
        links: vec![Link::new("Form results", back.clone())],
        back_url: back,
        active_tab: "edit1".into(),
        ..FormView::default()
    })
    .await
}
