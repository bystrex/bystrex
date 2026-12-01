//! Module settings `settings.php?mid=<id>`: a form from `options.toml`.
//! Values go to `settings/modules/<id>.toml`, secrets to `data/secrets/<id>.toml`;
//! a secret is not shown after saving.

use std::collections::BTreeMap;

use axum::response::Response;
use bystrex_core::package::{options, OptionDef, OptionType, Package};

use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::view::{Choice, Field, FormView, Tab};

fn field(o: &OptionDef, value: &str) -> Field {
    let kind = match (o.secret, o.kind) {
        (true, _) => "password",
        (_, OptionType::String) => "text",
        (_, OptionType::Text) => "textarea",
        (_, OptionType::Number) => "number",
        (_, OptionType::Bool) => "checkbox",
        (_, OptionType::Enum) => "select",
    };
    let mut f = Field::new(kind, o.code.clone(), o.name.clone()).required(o.required && !o.secret);
    f = match kind {
        "checkbox" => f.checked(value == "Y"),
        "password" => f,
        _ => f.value(value),
    };
    if o.kind == OptionType::Enum {
        f = f.options(
            o.values
                .iter()
                .map(|v| Choice::new(v.clone(), v.clone()))
                .collect(),
        );
    }
    let hint = match (o.secret, &o.hint) {
        (true, Some(h)) if !value.is_empty() => {
            Some(format!("{h}; saved — an empty field keeps the value"))
        }
        (true, None) if !value.is_empty() => {
            Some("saved — an empty field keeps the value".to_owned())
        }
        (_, h) => h.clone(),
    };
    match hint {
        Some(h) => f.hint(h),
        None => f,
    }
}

fn form(
    page: &Page<'_>,
    package: &Package,
    values: &BTreeMap<String, String>,
    errors: Vec<String>,
) -> FormView {
    let fields = package
        .manifest
        .options
        .iter()
        .map(|o| field(o, values.get(&o.code).map_or("", String::as_str)))
        .collect();
    FormView {
        title: format!("Module settings \"{}\"", package.manifest.module.name),
        tabs: vec![Tab::new("edit1", "Settings", fields)],
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        back_url: crate::urls::BASE.to_owned(),
        active_tab: "edit1".into(),
        ..FormView::default()
    }
}

/// Values from the form and validation errors.
fn collect(
    page: &Page<'_>,
    package: &Package,
    saved: &BTreeMap<String, String>,
) -> (BTreeMap<String, String>, Vec<String>) {
    let input = &page.req.form;
    let mut values = BTreeMap::new();
    let mut errors = Vec::new();
    for o in &package.manifest.options {
        let mut value = match o.kind {
            OptionType::Bool => if input.flag(&o.code) { "Y" } else { "N" }.to_owned(),
            OptionType::Text => input.get(&o.code).unwrap_or_default().to_owned(),
            _ => input.text(&o.code),
        };
        if o.secret && value.is_empty() {
            value = saved.get(&o.code).cloned().unwrap_or_default();
        }
        if o.required && value.trim().is_empty() {
            errors.push(format!("The \"{}\" field is not filled in.", o.name));
        } else if o.kind == OptionType::Number && !value.is_empty() && value.parse::<f64>().is_err()
        {
            errors.push(format!("The \"{}\" field must be a number.", o.name));
        } else if o.kind == OptionType::Enum && !value.is_empty() && !o.values.contains(&value) {
            errors.push(format!(
                "Field \"{}\": there is no option \"{value}\".",
                o.name
            ));
        }
        values.insert(o.code.clone(), value);
    }
    (values, errors)
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    let id = page.req.query.text("mid");
    if id == bystrex_core::socserv::MODULE {
        return super::socserv::show(page).await;
    }
    let package = crate::modules::by_id(page.site, &id).ok_or(AdminError::NotFound)?;
    let letter = crate::modules::letter(page.db, page.viewer, package).await?;
    if letter < bystrex_db::groups::FULL_MODULE {
        return Err(AdminError::Forbidden);
    }
    let root = page.admin.app.root();
    let saved = options::read(root, package);
    if !page.req.is_post() {
        return page.form(&form(page, package, &saved, Vec::new())).await;
    }
    let (values, errors) = collect(page, package, &saved);
    if !errors.is_empty() {
        return page.form(&form(page, package, &values, errors)).await;
    }
    options::write(root, package, &values)
        .map_err(|e| AdminError::Internal(format!("settings of module {id} not saved: {e}")))?;
    page.log(
        package.id(),
        "options.update",
        "module",
        package.id(),
        "Module settings",
    )
    .await?;
    Ok(see_other(&format!(
        "{}&saved=Y",
        crate::modules::settings_url(package.id())
    )))
}
