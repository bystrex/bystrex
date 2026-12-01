//! Mail templates (`message_admin.php`, `message_edit.php`) and SMS templates
//! (`sms_template_admin.php`, `sms_template_edit.php`): an event type has any number
//! of templates with `#FIELD#` macros.

use axum::response::Response;
use bystrex_core::mail::{self as core_mail, Letter};
use bystrex_db::mail::{self, Kind, Template, TemplateInput};
use bystrex_db::{groups, DbError};

use super::mail_types::types_url;
use super::Page;
use crate::error::AdminError;
use crate::params::Params;
use crate::see_other;
use crate::urls::{self, enc};
use crate::view::{Cell, Choice, Column, Field, FormView, Link, ListView, Row, RowAction, Tab};

fn pages(kind: Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::Email => ("message_admin.php", "message_edit.php"),
        Kind::Sms => ("sms_template_admin.php", "sms_template_edit.php"),
    }
}

pub(crate) fn list_url(kind: Kind, event: Option<&str>) -> String {
    let base = format!("{}?lang=ru", urls::page(pages(kind).0));
    match event {
        Some(code) => format!("{base}&find_type_id={}", enc(code)),
        None => base,
    }
}

fn edit_url(kind: Kind, id: Option<i64>) -> String {
    let base = format!("{}?lang=ru", urls::page(pages(kind).1));
    match id {
        Some(id) => format!("{base}&ID={id}"),
        None => base,
    }
}

async fn type_choices(page: &Page<'_>) -> Result<Vec<Choice>, AdminError> {
    Ok(mail::types(page.db)
        .await?
        .into_iter()
        .map(|t| Choice::new(&t.code, format!("[{}] {}", t.code, t.name)))
        .collect())
}

pub(crate) async fn list(page: &Page<'_>, kind: Kind) -> Result<Response, AdminError> {
    let writable = page.require_main('R').await? >= groups::FULL_MODULE;
    let find = page.req.query.text("find_type_id");
    let event = Some(find.as_str()).filter(|f| !f.is_empty());
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        let action = page.req.form.text("row_action");
        if let Some(id) = action.strip_prefix("delete:").and_then(|i| i.parse().ok()) {
            if mail::delete_template(page.db, id).await? {
                page.log(
                    "main",
                    "mail_template.delete",
                    "mail_template",
                    id,
                    kind.as_str(),
                )
                .await?;
            }
        }
        return Ok(see_other(&list_url(kind, event)));
    }
    let rows = mail::templates(page.db, kind, event)
        .await?
        .into_iter()
        .map(|t| {
            let edit = edit_url(kind, Some(t.id));
            let mut actions = vec![RowAction::link("Edit", edit.clone())];
            if writable {
                actions.push(
                    RowAction::post("Delete", format!("delete:{}", t.id))
                        .confirm("Delete the template?"),
                );
            }
            let summary = match kind {
                Kind::Email => t.subject.clone(),
                Kind::Sms => t.body.chars().take(80).collect(),
            };
            Row {
                id: t.id.to_string(),
                cells: vec![
                    Cell::link(t.id.to_string(), edit.clone()),
                    Cell::flag(t.active),
                    Cell::text(&t.event_code),
                    Cell::link(summary, edit.clone()),
                    Cell::text(&t.email_to),
                ],
                actions,
                edit_url: Some(edit),
            }
        })
        .collect();
    let mut types = vec![Choice::new("", "(all)")];
    types.extend(type_choices(page).await?);
    let (title, add, second) = match kind {
        Kind::Email => ("Mail templates", "Add template", "Subject"),
        Kind::Sms => ("SMS templates", "Add SMS template", "Text"),
    };
    let mut buttons = Vec::new();
    if writable {
        let mut url = edit_url(kind, None);
        if let Some(code) = event {
            url.push_str(&format!("&EVENT_NAME={}", enc(code)));
        }
        buttons.push(Link::new(add, url));
    }
    buttons.push(Link::new("Event types", types_url()));
    let view = ListView {
        title: title.into(),
        buttons,
        filter: vec![Field::new("select", "find_type_id", "Event type")
            .options(types)
            .value(find.clone())],
        reset_url: list_url(kind, None),
        columns: ["ID", "Act.", "Event type", second, "Recipient"]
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

fn from_form(form: &Params) -> TemplateInput {
    let text = |key: &str| form.text(key).trim().to_owned();
    TemplateInput {
        event_code: text("EVENT_NAME"),
        active: form.flag("ACTIVE"),
        letter: Letter {
            from: text("EMAIL_FROM"),
            to: text("EMAIL_TO"),
            cc: text("CC"),
            bcc: text("BCC"),
            subject: text("SUBJECT"),
            body: form.text("MESSAGE").replace("\r\n", "\n"),
            html: form.text("BODY_TYPE") == "html",
        },
    }
}

fn view(
    page: &Page<'_>,
    kind: Kind,
    id: Option<i64>,
    t: &TemplateInput,
    types: Vec<Choice>,
    help: String,
    errors: Vec<String>,
) -> FormView {
    let l = &t.letter;
    let text = |name: &str, label: &str, value: &str| Field::new("text", name, label).value(value);
    let mut fields = vec![
        Field::new("checkbox", "ACTIVE", "Active").checked(t.active),
        Field::new("select", "EVENT_NAME", "Event type")
            .options(types)
            .value(&t.event_code)
            .required(true),
    ];
    match kind {
        Kind::Email => fields.extend([
            text("EMAIL_FROM", "From", &l.from).required(true),
            text("EMAIL_TO", "To", &l.to)
                .required(true)
                .hint("several addresses separated by commas"),
            text("CC", "Cc", &l.cc),
            text("BCC", "Bcc", &l.bcc),
            text("SUBJECT", "Subject", &l.subject),
            Field::new("select", "BODY_TYPE", "Message type")
                .options(vec![
                    Choice::new("text", "Text"),
                    Choice::new("html", "HTML"),
                ])
                .value(if l.html { "html" } else { "text" }),
        ]),
        Kind::Sms => fields.extend([
            text("EMAIL_FROM", "Sender", &l.from).hint("#DEFAULT_SMS_FROM# by default"),
            text("EMAIL_TO", "Recipient", &l.to)
                .required(true)
                .hint("a phone number or a macro: #PHONE#"),
        ]),
    }
    fields.push(
        Field::new("textarea", "MESSAGE", "Message")
            .value(&l.body)
            .hint(help),
    );
    // Preview: system fields are substituted, event fields stay as macros.
    let shown = l.fill(&core_mail::system_fields(&page.site.project.config));
    let mut preview = Vec::new();
    match kind {
        Kind::Email => preview.extend([
            Field::readonly("From", shown.from),
            Field::readonly("To", shown.to),
            Field::readonly("Subject", shown.subject),
        ]),
        Kind::Sms => preview.push(Field::readonly("Recipient", shown.to)),
    }
    preview.push(Field::readonly("Message", shown.body));
    let what = match kind {
        Kind::Email => "Mail template",
        Kind::Sms => "SMS template",
    };
    FormView {
        title: match id {
            Some(id) => format!("{what} #{id}"),
            None => format!("{what}: new"),
        },
        tabs: vec![
            Tab::new("edit1", "Template", fields),
            Tab::new("edit2", "Preview", preview),
        ],
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        links: vec![Link::new("Template list", list_url(kind, None))],
        back_url: list_url(kind, None),
        active_tab: "edit1".into(),
        ..FormView::default()
    }
}

/// Text hint: the event type's fields and the system fields.
async fn help(page: &Page<'_>, code: &str) -> Result<String, AdminError> {
    let fields = match mail::event_type(page.db, code).await? {
        Some(t) if !t.description.trim().is_empty() => {
            format!(
                "Event fields: {}.",
                t.description.lines().collect::<Vec<_>>().join("; ")
            )
        }
        _ => String::new(),
    };
    Ok(format!(
        "{fields}Always available: #SITE_NAME#, #SERVER_NAME#, #DEFAULT_EMAIL_FROM#, #SITE_DIR#."
    ))
}

fn problems(kind: Kind, t: &TemplateInput) -> Vec<String> {
    let mut out = Vec::new();
    if t.event_code.is_empty() {
        out.push("No event type selected.".into());
    }
    if kind == Kind::Email && t.letter.from.is_empty() {
        out.push("The \"From\" field is not filled in.".into());
    }
    if t.letter.to.is_empty() {
        out.push(match kind {
            Kind::Email => "The \"To\" field is not filled in.".into(),
            Kind::Sms => "The \"Recipient\" field is not filled in.".into(),
        });
    }
    if kind == Kind::Sms && t.letter.body.trim().is_empty() {
        out.push("The message text is not filled in.".into());
    }
    out
}

pub(crate) async fn edit(page: &Page<'_>, kind: Kind) -> Result<Response, AdminError> {
    let writable = page.require_main('R').await? >= groups::FULL_MODULE;
    let id = page.req.query.int("ID");
    let current: Option<Template> = match id {
        Some(id) => Some(
            mail::template(page.db, id)
                .await?
                .filter(|t| t.kind == kind.as_str())
                .ok_or(AdminError::NotFound)?,
        ),
        None => None,
    };
    let types = type_choices(page).await?;
    if !page.req.is_post() {
        let input = match &current {
            Some(t) => TemplateInput {
                event_code: t.event_code.clone(),
                active: t.active,
                letter: t.letter(),
            },
            None => TemplateInput {
                event_code: page.req.query.text("EVENT_NAME"),
                active: true,
                letter: Letter {
                    from: match kind {
                        Kind::Email => "#DEFAULT_EMAIL_FROM#".into(),
                        Kind::Sms => "#DEFAULT_SMS_FROM#".into(),
                    },
                    ..Letter::default()
                },
            },
        };
        let mut errors = Vec::new();
        if !writable {
            errors.push("Insufficient permissions to edit.".into());
        }
        let help = help(page, &input.event_code).await?;
        return page
            .form(&view(page, kind, id, &input, types, help, errors))
            .await;
    }
    if !writable {
        return Err(AdminError::Forbidden);
    }
    let input = from_form(&page.req.form);
    let mut errors = problems(kind, &input);
    let mut saved = None;
    if errors.is_empty() {
        match mail::save_template(page.db, id, kind, &input).await {
            Ok(new_id) => saved = Some(new_id),
            Err(DbError::InvalidArgument(message)) => errors.push(message),
            Err(other) => return Err(other.into()),
        }
    }
    let Some(saved) = saved else {
        let help = help(page, &input.event_code).await?;
        return page
            .form(&view(page, kind, id, &input, types, help, errors))
            .await;
    };
    let action = if id.is_some() {
        "mail_template.update"
    } else {
        "mail_template.add"
    };
    page.log("main", action, "mail_template", saved, &input.event_code)
        .await?;
    let to = if page.req.form.has("apply") {
        format!("{}&saved=Y", edit_url(kind, Some(saved)))
    } else {
        list_url(kind, None)
    };
    Ok(see_other(&to))
}
