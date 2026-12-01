//! "Product settings → Mail and SMS events → Event types" (`type_admin.php`,
//! `type_edit.php`): event code, name and field description for templates.

use axum::response::Response;
use bystrex_db::mail::{self, EventType, Kind};
use bystrex_db::{groups, DbError};

use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls::{self, enc};
use crate::view::{Cell, Column, Field, FormView, Link, ListView, Row, RowAction, Tab};

pub(crate) fn types_url() -> String {
    format!("{}?lang=ru", urls::page("type_admin.php"))
}

pub(crate) fn type_edit_url(code: Option<&str>) -> String {
    match code {
        Some(code) => format!(
            "{}?lang=ru&EVENT_NAME={}",
            urls::page("type_edit.php"),
            enc(code)
        ),
        None => format!("{}?lang=ru", urls::page("type_edit.php")),
    }
}

pub(crate) async fn list(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = page.require_main('R').await? >= groups::FULL_MODULE;
    let mut errors = Vec::new();
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        let action = page.req.form.text("row_action");
        if let Some(code) = action.strip_prefix("delete:") {
            if mail::delete_type(page.db, code).await? {
                page.log("main", "mail_type.delete", "mail_type", code, code)
                    .await?;
            } else {
                errors.push(format!("Event type {code} not found."));
            }
        }
        if errors.is_empty() {
            return Ok(see_other(&types_url()));
        }
    }
    let emails = mail::templates(page.db, Kind::Email, None).await?;
    let sms = mail::templates(page.db, Kind::Sms, None).await?;
    let rows = mail::types(page.db)
        .await?
        .into_iter()
        .map(|t| {
            let edit = type_edit_url(Some(&t.code));
            let count =
                |list: &[mail::Template]| list.iter().filter(|m| m.event_code == t.code).count();
            let mut actions = vec![
                RowAction::link("Edit", edit.clone()),
                RowAction::link(
                    "Mail templates",
                    super::mail_templates::list_url(Kind::Email, Some(&t.code)),
                ),
            ];
            if writable {
                actions.push(
                    RowAction::post("Delete", format!("delete:{}", t.code))
                        .confirm("Delete the event type with its templates?"),
                );
            }
            Row {
                id: t.code.clone(),
                cells: vec![
                    Cell::link(&t.code, edit.clone()),
                    Cell::text(&t.name),
                    Cell::num(i64::try_from(count(&emails)).unwrap_or(0)),
                    Cell::num(i64::try_from(count(&sms)).unwrap_or(0)),
                    Cell::num(t.sort),
                ],
                actions,
                edit_url: Some(edit),
            }
        })
        .collect();
    let view = ListView {
        title: "Mail event types".into(),
        buttons: if writable {
            vec![Link::new("Add type", type_edit_url(None))]
        } else {
            Vec::new()
        },
        columns: ["Event type", "Name", "Emails", "SMS", "Sort"]
            .iter()
            .map(|t| Column {
                title: (*t).into(),
                sort_url: None,
                sorted: None,
            })
            .collect(),
        rows,
        errors,
        ..ListView::default()
    };
    page.list(&view).await
}

fn view(t: &EventType, existing: bool, errors: Vec<String>, saved: bool) -> FormView {
    let fields = vec![
        Field::new("text", "EVENT_NAME", "Event type")
            .value(&t.code)
            .required(true)
            .hint("the code that triggers the event from code: FEEDBACK_FORM; uppercase ASCII letters, digits and _"),
        Field::new("text", "NAME", "Name")
            .value(&t.name)
            .required(true),
        Field::new("number", "SORT", "Sort").value(t.sort.to_string()),
        Field::new("textarea", "DESCRIPTION", "Field description")
            .value(&t.description)
            .hint("one line per field: #FIELD# — what it holds; shown when editing templates"),
    ];
    FormView {
        title: if existing {
            format!("Event type {}", t.code)
        } else {
            "New mail event type".into()
        },
        tabs: vec![Tab::new("edit1", "Event type", fields)],
        errors,
        notice: saved.then(|| "Changes saved.".into()),
        links: vec![Link::new("Event types", types_url())],
        back_url: types_url(),
        active_tab: "edit1".into(),
        ..FormView::default()
    }
}

pub(crate) async fn edit(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = page.require_main('R').await? >= groups::FULL_MODULE;
    let old = page.req.query.get("EVENT_NAME").map(str::to_owned);
    let current = match &old {
        Some(code) => Some(
            mail::event_type(page.db, code)
                .await?
                .ok_or(AdminError::NotFound)?,
        ),
        None => None,
    };
    let saved = page.req.query.get("saved") == Some("Y");
    if !page.req.is_post() {
        let t = current.clone().unwrap_or(EventType {
            code: String::new(),
            name: String::new(),
            description: String::new(),
            sort: 100,
        });
        let mut errors = Vec::new();
        if !writable {
            errors.push("Insufficient permissions to edit.".into());
        }
        return page.form(&view(&t, current.is_some(), errors, saved)).await;
    }
    if !writable {
        return Err(AdminError::Forbidden);
    }
    let form = &page.req.form;
    let t = EventType {
        code: form.text("EVENT_NAME").trim().to_owned(),
        name: form.text("NAME").trim().to_owned(),
        description: form.text("DESCRIPTION").replace("\r\n", "\n"),
        sort: form.int("SORT").unwrap_or(100),
    };
    let mut errors = Vec::new();
    if t.name.is_empty() {
        errors.push("The name is not filled in.".into());
    }
    if errors.is_empty() {
        match mail::save_type(page.db, old.as_deref(), &t).await {
            Ok(()) => {}
            Err(DbError::InvalidArgument(message)) => errors.push(message),
            Err(other) => return Err(other.into()),
        }
    }
    if !errors.is_empty() {
        return page.form(&view(&t, current.is_some(), errors, false)).await;
    }
    let action = if old.is_some() {
        "mail_type.update"
    } else {
        "mail_type.add"
    };
    page.log("main", action, "mail_type", &t.code, &t.name)
        .await?;
    let to = if form.has("apply") {
        format!("{}&saved=Y", type_edit_url(Some(&t.code)))
    } else {
        types_url()
    };
    Ok(see_other(&to))
}
