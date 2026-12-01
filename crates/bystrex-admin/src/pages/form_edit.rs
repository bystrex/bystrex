//! Web form settings (`form_edit.php`): the "Form" tab holds the name, code,
//! button, text after submission and the mail address; "Fields" is the field table.
//! Saving writes `forms/<code>.toml`, checks the project and reloads the site.

use axum::response::Response;
use bystrex_core::forms::{self as core_forms, event_code, FieldKind, FormDef, FormField};
use bystrex_db::{forms, groups, mail, DbError};

use super::forms::{edit_url, list_url, require, results_url, MODULE};
use super::schema_files as sf;
use super::Page;
use crate::error::AdminError;
use crate::params::Params;
use crate::see_other;
use crate::view::{Choice, Field, FormView, Grid, Link, Tab};

const NEW_ROWS: usize = 3;

fn opt(text: String) -> Option<String> {
    Some(text).filter(|t| !t.is_empty())
}

/// Form description from the submitted fields; errors are per table row.
fn from_form(form: &Params) -> (FormDef, Vec<String>) {
    let text = |key: &str| form.text(key).trim().to_owned();
    let count = form
        .int("F_COUNT")
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0)
        .min(500);
    let mut fields = Vec::new();
    let mut errors = Vec::new();
    for n in 0..count {
        let key = |f: &str| format!("F{n}_{f}");
        let code = text(&key("CODE"));
        let title = text(&key("TITLE"));
        if form.flag(&key("DEL")) || (code.is_empty() && title.is_empty()) {
            continue;
        }
        if code.is_empty() || title.is_empty() {
            errors.push(format!(
                "Field {}: both a code and a title are required.",
                n + 1
            ));
            continue;
        }
        let options: Vec<String> = text(&key("OPTIONS"))
            .split(';')
            .map(|o| o.trim().to_owned())
            .filter(|o| !o.is_empty())
            .collect();
        fields.push(FormField {
            code,
            title,
            kind: FieldKind::parse(&text(&key("TYPE"))).unwrap_or_default(),
            required: form.flag(&key("REQUIRED")),
            options,
            default: opt(text(&key("DEFAULT"))),
        });
    }
    let def = FormDef {
        name: text("NAME"),
        button: opt(text("BUTTON")),
        success: opt(text("SUCCESS")),
        email_to: opt(text("EMAIL_TO")),
        id: None,
        fields,
    };
    (def, errors)
}

fn view(
    page: &Page<'_>,
    code: Option<&str>,
    def: &FormDef,
    writable: bool,
    errors: Vec<String>,
) -> FormView {
    let text = |name: &str, label: &str, value: &str| Field::new("text", name, label).value(value);
    let mut main = vec![text("NAME", "Name", &def.name).required(true)];
    match code {
        Some(code) => {
            main.push(Field::readonly("Symbolic ID", code));
            main.push(Field::readonly(
                "File",
                format!("{}/{code}.toml", core_forms::DIR),
            ));
        }
        None => main.push(
            text(
                "SID",
                "Symbolic ID",
                &page.req.form.text("SID"),
            )
            .required(true)
            .hint("ASCII letters, digits, _ and -; it is also the file name and part of the mail event"),
        ),
    }
    main.extend([
        text("BUTTON", "Button text", def.button.as_deref().unwrap_or_default())
            .hint("\"Submit\" by default"),
        Field::new("textarea", "SUCCESS", "Text after submission")
            .value(def.success.as_deref().unwrap_or_default()),
        text("EMAIL_TO", "Send results by e-mail", def.email_to.as_deref().unwrap_or_default())
            .hint("the address for the mail template created with the first result; after that the mail is edited in mail templates"),
    ]);
    if let Some(code) = code {
        main.push(Field::readonly("Mail event", event_code(code)));
        main.push(Field::readonly(
            "Output on a page",
            format!("{{{{ block(\"bx:form\", name=\"{code}\") }}}}"),
        ));
    }
    let kinds: Vec<Choice> = FieldKind::ALL
        .iter()
        .map(|(_, value, label)| Choice::new(*value, *label))
        .collect();
    let total = def.fields.len() + NEW_ROWS;
    let rows = (0..total)
        .map(|n| {
            let f = def.fields.get(n);
            let key = |c: &str| format!("F{n}_{c}");
            let value = |get: fn(&FormField) -> String| f.map(get).unwrap_or_default();
            vec![
                Field::new("text", key("CODE"), "").value(value(|f| f.code.clone())),
                Field::new("text", key("TITLE"), "").value(value(|f| f.title.clone())),
                Field::new("select", key("TYPE"), "")
                    .options(kinds.clone())
                    .value(value(|f| f.kind.as_str().to_owned())),
                Field::new("checkbox", key("REQUIRED"), "").checked(f.is_some_and(|f| f.required)),
                Field::new("text", key("OPTIONS"), "").value(value(|f| f.options.join("; "))),
                Field::new("text", key("DEFAULT"), "")
                    .value(value(|f| f.default.clone().unwrap_or_default())),
                if f.is_some() {
                    Field::new("checkbox", key("DEL"), "")
                } else {
                    Field::readonly("", "")
                },
            ]
        })
        .collect();
    let grid = Field::grid(
        "Form fields",
        Grid {
            columns: ["Code", "Title", "Type", "Req.", "Options", "Default", "Del."]
                .iter()
                .map(|c| (*c).to_owned())
                .collect(),
            rows,
        },
    )
    .hint("The field code is the #CODE# macro in the mail. Options for a list, radio buttons and checkboxes are separated by \";\".");
    let mut errors = errors;
    if !writable {
        errors.insert(0, "Insufficient permissions to edit.".into());
    }
    let mut links = vec![Link::new("Form list", list_url())];
    if let Some(code) = code {
        links.push(Link::new("Results", results_url(code)));
    }
    FormView {
        title: match code {
            Some(_) => format!("Web form \"{}\"", def.name),
            None => "New web form".into(),
        },
        tabs: vec![
            Tab::new("edit1", "Form", main),
            Tab::new("edit2", "Fields", vec![grid]),
        ],
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        links,
        back_url: list_url(),
        active_tab: "edit1".into(),
        hidden: vec![Choice::new("F_COUNT", total.to_string())],
        ..FormView::default()
    }
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = require(page, 'R').await? >= groups::FULL_MODULE;
    let project = &page.site.project;
    let code = page.req.query.get("WEB_FORM_ID").map(str::to_owned);
    let current = match &code {
        Some(code) => Some(
            project
                .forms
                .get(code)
                .cloned()
                .ok_or(AdminError::NotFound)?,
        ),
        None => None,
    };
    if !page.req.is_post() {
        let def = current.unwrap_or_else(|| FormDef {
            fields: vec![FormField {
                code: "NAME".into(),
                title: "Name".into(),
                required: true,
                ..FormField::default()
            }],
            ..FormDef::default()
        });
        return page
            .form(&view(page, code.as_deref(), &def, writable, Vec::new()))
            .await;
    }
    if !writable {
        return Err(AdminError::Forbidden);
    }
    let form = &page.req.form;
    let target = code
        .clone()
        .unwrap_or_else(|| form.text("SID").trim().to_owned());
    let (mut def, mut errors) = from_form(form);
    // The previous form ID (migration from Bitrix) is not edited in the table; it is kept.
    def.id = code
        .as_deref()
        .and_then(|c| project.forms.get(c))
        .and_then(|f| f.id);
    if def.name.is_empty() {
        errors.push("The name is not filled in.".into());
    }
    if code.is_none() {
        if !core_forms::is_code(&target) {
            errors.push("Symbolic ID: ASCII letters, digits, _ and -.".into());
        } else if project.forms.contains_key(&target) {
            errors.push(format!("Form \"{target}\" already exists."));
        }
    }
    if errors.is_empty() {
        let text = def
            .to_toml()
            .map_err(|e| AdminError::Internal(e.to_string()))?;
        let dir = project.root.join(core_forms::DIR);
        std::fs::create_dir_all(&dir)
            .map_err(|e| AdminError::Internal(format!("{}: {e}", dir.display())))?;
        let path = dir.join(format!("{target}.toml"));
        if let Err(found) = sf::save(page, &[(&path, Some(text))]).await? {
            errors = found;
        }
    }
    if !errors.is_empty() {
        return page
            .form(&view(page, code.as_deref(), &def, true, errors))
            .await;
    }
    // The mail event and mail template are created right away so they can be edited.
    match forms::ensure_event(page.db, &target, &def).await {
        Ok(()) | Err(DbError::InvalidArgument(_)) => {}
        Err(other) => return Err(other.into()),
    }
    // The event type's field description follows the form.
    if let Some(mut kind) = mail::event_type(page.db, &event_code(&target)).await? {
        kind.description = def.mail_description();
        mail::save_type(page.db, Some(&kind.code.clone()), &kind).await?;
    }
    let action = if code.is_some() {
        "form.update"
    } else {
        "form.add"
    };
    page.log(MODULE, action, "form", &target, &def.name).await?;
    let to = if form.has("apply") {
        format!("{}&saved=Y", edit_url(Some(&target)))
    } else {
        list_url()
    };
    Ok(see_other(&to))
}
