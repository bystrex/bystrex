//! Module page `/bitrix/admin/<vendor>_<module>_<page>.php`.
//! The `bystrex.admin.page` handler receives the request and returns a list
//! or form description; the look is shared by the whole admin, a module does not insert its own markup.

use axum::response::Response;
use bystrex_core::package::Package;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::Page;
use crate::error::AdminError;
use crate::params::Params;
use crate::see_other;
use crate::view::{
    Cell, Choice, Column, Field, FormView, Link, ListView, Pager, Row, RowAction, Tab,
};

/// Page handler response.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Answer {
    List(ListDto),
    Form(FormDto),
    Redirect(String),
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ListDto {
    title: String,
    buttons: Vec<LinkDto>,
    filter: Vec<FieldDto>,
    columns: Vec<String>,
    rows: Vec<RowDto>,
    actions: Vec<ChoiceDto>,
    /// Pagination: total records and page size.
    total: Option<u64>,
    page_size: Option<u64>,
    notice: Option<String>,
    errors: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RowDto {
    id: Value,
    cells: Vec<Value>,
    url: Option<String>,
    actions: Vec<ActionDto>,
}

#[derive(Debug, Deserialize)]
struct ActionDto {
    title: String,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    action: Option<String>,
    #[serde(default)]
    confirm: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LinkDto {
    title: String,
    url: String,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ChoiceDto {
    Plain(String),
    Pair { value: String, title: String },
}

impl ChoiceDto {
    fn choice(self) -> Choice {
        match self {
            Self::Plain(v) => Choice::new(v.clone(), v),
            Self::Pair { value, title } => Choice::new(value, title),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct FieldDto {
    #[serde(rename = "type")]
    kind: String,
    name: String,
    label: String,
    value: Value,
    values: Vec<String>,
    options: Vec<ChoiceDto>,
    required: bool,
    hint: Option<String>,
    empty: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct TabDto {
    id: String,
    title: String,
    fields: Vec<FieldDto>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct FormDto {
    title: String,
    tabs: Vec<TabDto>,
    /// Fields without tabs go to a single "Parameters" tab.
    fields: Vec<FieldDto>,
    links: Vec<LinkDto>,
    back_url: Option<String>,
    notice: Option<String>,
    errors: Vec<String>,
}

/// Field types the common form view knows.
const KINDS: &[&str] = &[
    "text",
    "number",
    "textarea",
    "checkbox",
    "select",
    "multiselect",
    "password",
    "readonly",
    "heading",
    "date",
];

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Bool(b) => if *b { "Y" } else { "N" }.to_owned(),
        other => other.to_string(),
    }
}

fn field(dto: FieldDto) -> Field {
    let kind = KINDS
        .iter()
        .copied()
        .find(|k| *k == dto.kind)
        .unwrap_or("text");
    let value = text_of(&dto.value);
    let mut f = Field::new(kind, dto.name, dto.label)
        .options(dto.options.into_iter().map(ChoiceDto::choice).collect())
        .values(dto.values)
        .required(dto.required);
    f = if kind == "checkbox" {
        f.checked(value == "Y")
    } else {
        f.value(value)
    };
    if let Some(hint) = dto.hint {
        f = f.hint(hint);
    }
    if let Some(empty) = dto.empty {
        f = f.empty(empty);
    }
    f
}

fn cell(v: Value) -> Cell {
    match v {
        Value::Object(o) => {
            let text = o.get("text").map(text_of).unwrap_or_default();
            match o.get("url").and_then(Value::as_str) {
                Some(url) => Cell::link(text, url),
                None => Cell::text(text),
            }
        }
        Value::Bool(b) => Cell::flag(b),
        Value::Number(n) => n
            .as_i64()
            .map_or_else(|| Cell::text(n.to_string()), Cell::num),
        other => Cell::text(text_of(&other)),
    }
}

fn row(dto: RowDto) -> Row {
    let actions = dto
        .actions
        .into_iter()
        .map(|a| {
            let base = match (a.url, a.action) {
                (Some(url), _) => RowAction::link(a.title, url),
                (None, action) => RowAction::post(a.title, action.unwrap_or_default()),
            };
            match a.confirm {
                Some(text) => base.confirm(text),
                None => base,
            }
        })
        .collect();
    Row {
        id: text_of(&dto.id),
        cells: dto.cells.into_iter().map(cell).collect(),
        actions,
        edit_url: dto.url,
    }
}

/// Request parameters as an object: a repeated key becomes an array of values.
fn object(params: &Params) -> Value {
    let mut out = Map::new();
    for (k, v) in &params.0 {
        match out.get_mut(k) {
            Some(Value::Array(list)) => list.push(json!(v)),
            Some(first) => *first = json!([first.take(), v]),
            None => {
                out.insert(k.clone(), json!(v));
            }
        }
    }
    Value::Object(out)
}

/// Page address with a replaced parameter.
fn with(page: &Page<'_>, key: &str, value: &str) -> String {
    let mut parts: Vec<String> = page
        .req
        .query
        .0
        .iter()
        .filter(|(k, _)| k != key)
        .map(|(k, v)| format!("{}={}", crate::urls::enc(k), crate::urls::enc(v)))
        .collect();
    parts.push(format!("{key}={}", crate::urls::enc(value)));
    format!("{}?{}", page.req.uri.path(), parts.join("&"))
}

pub(crate) async fn show(
    page: &Page<'_>,
    package: &Package,
    name: &str,
) -> Result<Response, AdminError> {
    let letter = crate::modules::letter(page.db, page.viewer, package).await?;
    // Viewing needs "read" permission, changing needs full permission on the module.
    let need = if page.req.is_post() { 'W' } else { 'R' };
    if letter < need {
        return Err(AdminError::Forbidden);
    }
    let request = json!({
        "method": page.req.method.as_str(),
        "query": object(&page.req.query),
        "form": object(&page.req.form),
        "url": page.req.url(),
        "right": letter.to_string(),
        "user": { "id": page.viewer.user.id, "login": page.viewer.user.login },
    });
    let answer = page
        .admin
        .app
        .module_page(package.id(), name, &request)
        .await
        .map_err(AdminError::Internal)?;
    let answer: Answer = serde_json::from_value(answer).map_err(|e| {
        AdminError::Internal(format!(
            "module {}: page {name} returned neither a list, nor a form, nor a redirect: {e}",
            package.id()
        ))
    })?;
    match answer {
        Answer::Redirect(to) if bystrex_core::urlmask::local_path(&to) => Ok(see_other(&to)),
        Answer::Redirect(_) => Err(AdminError::Internal(format!(
            "module {}: redirect only to an address of this site",
            package.id()
        ))),
        Answer::List(list) => {
            let number = page
                .req
                .query
                .int("PAGEN_1")
                .and_then(|p| u64::try_from(p).ok())
                .unwrap_or(1);
            let pager = list.total.map(|total| {
                Pager::new(number, list.page_size.unwrap_or(20), total, |n| {
                    with(page, "PAGEN_1", &n.to_string())
                })
            });
            let view = ListView {
                title: list.title,
                buttons: list
                    .buttons
                    .into_iter()
                    .map(|l| Link::new(l.title, l.url))
                    .collect(),
                filter: list.filter.into_iter().map(field).collect(),
                reset_url: page.req.uri.path().to_owned(),
                columns: list
                    .columns
                    .into_iter()
                    .map(|title| Column {
                        title,
                        sort_url: None,
                        sorted: None,
                    })
                    .collect(),
                rows: list.rows.into_iter().map(row).collect(),
                actions: list.actions.into_iter().map(ChoiceDto::choice).collect(),
                pager,
                notice: list.notice,
                errors: list.errors,
                ..ListView::default()
            };
            page.list(&view).await
        }
        Answer::Form(form) => {
            let mut tabs: Vec<Tab> = form
                .tabs
                .into_iter()
                .map(|t| Tab::new(&t.id, t.title, t.fields.into_iter().map(field).collect()))
                .collect();
            if !form.fields.is_empty() {
                tabs.insert(
                    0,
                    Tab::new(
                        "edit",
                        "Parameters",
                        form.fields.into_iter().map(field).collect(),
                    ),
                );
            }
            let active = tabs.first().map(|t| t.id.clone()).unwrap_or_default();
            let view = FormView {
                title: form.title,
                tabs,
                errors: form.errors,
                notice: form.notice,
                links: form
                    .links
                    .into_iter()
                    .map(|l| Link::new(l.title, l.url))
                    .collect(),
                back_url: form
                    .back_url
                    .unwrap_or_else(|| crate::urls::BASE.to_owned()),
                active_tab: page
                    .req
                    .form
                    .get("active_tab")
                    .map_or(active, str::to_owned),
                ..FormView::default()
            };
            page.form(&view).await
        }
    }
}
