//! "Social services" module settings (`settings.php?mid=socialservices`):
//! tabs "Settings" (the service list with order and application
//! keys) and "Authorization" (registration and per-group bans). Permissions are the main
//! module, `W`.

use axum::response::Response;
use bystrex_core::socserv::{self, Provider, Settings, CUSTOM_OPTIONS, PROVIDERS};
use bystrex_db::groups;

use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::socserv::redirect_uri;
use crate::view::{Choice, Field, FormView, Grid, Tab};

pub(crate) fn url() -> String {
    crate::modules::settings_url(socserv::MODULE)
}

const SAVED_HINT: &str = "saved — an empty field keeps the value";

fn provider_fields(page: &Page<'_>, s: &Settings, p: &Provider) -> Vec<Field> {
    let mut out = vec![
        Field::heading(format!("{} settings", p.name)),
        Field::new("text", p.client_option, p.client_label).value(s.get(p.client_option)),
    ];
    let mut secret = Field::new("password", p.secret_option, p.secret_label);
    if !s.get(p.secret_option).is_empty() {
        secret = secret.hint(SAVED_HINT);
    }
    out.push(secret);
    if p.authorize_url.is_empty() {
        out.extend(
            CUSTOM_OPTIONS
                .iter()
                .map(|(code, label)| Field::new("text", *code, *label).value(s.get(code))),
        );
    }
    out.push(Field::readonly(
        "Address for the app:",
        redirect_uri(&page.req.headers, &page.site.project.config, p.tool),
    ));
    out
}

fn group_select(code: &str, label: &str, all: &[Choice], picked: &[i64]) -> Field {
    Field::new("multiselect", format!("{code}[]"), label)
        .options(all.to_vec())
        .values(picked.iter().map(i64::to_string).collect())
}

async fn view(page: &Page<'_>, s: &Settings, errors: Vec<String>) -> Result<FormView, AdminError> {
    let rows = s
        .ordered()
        .into_iter()
        .enumerate()
        .map(|(n, (p, on))| {
            vec![
                Field::new("checkbox", format!("ON_{}", p.id), "").checked(on),
                Field::readonly("", p.name),
                Field::new("number", format!("SORT_{}", p.id), "")
                    .value(((n + 1) * 10).to_string()),
            ]
        })
        .collect();
    let mut main = vec![
        Field::heading("External services"),
        Field::grid(
            "Service list:",
            Grid {
                columns: ["On", "Service", "Order"]
                    .iter()
                    .map(|c| (*c).to_owned())
                    .collect(),
                rows,
            },
        )
        .hint("order is the order of buttons on the site; a service is shown when all its fields are filled in"),
    ];
    for p in PROVIDERS {
        main.extend(provider_fields(page, s, p));
    }
    let all: Vec<Choice> = groups::list(page.db)
        .await?
        .into_iter()
        .filter(|g| g.active)
        .map(|g| Choice::new(g.id.to_string(), format!("{} [{}]", g.name, g.id)))
        .collect();
    let auth = vec![
        Field::heading("Registration and sign-in"),
        Field::new(
            "checkbox",
            "allow_registration",
            "Allow new users to register via social networks:",
        )
        .checked(s.allow_registration())
        .hint("without this, you can sign in only to an already linked account"),
        group_select(
            "new_user_registration_def_group",
            "New user groups:",
            &all,
            &s.new_user_groups(),
        ),
        group_select(
            "group_deny_auth",
            "User groups that may not sign in via social services:",
            &all,
            &s.group_deny_auth(),
        ),
        group_select(
            "group_deny_split",
            "User groups that may not link social services:",
            &all,
            &s.group_deny_split(),
        ),
    ];
    Ok(FormView {
        title: "Settings of the \"Social services\" module".into(),
        tabs: vec![
            Tab::new("edit1", "Settings", main),
            Tab::new("edit2", "Sign-in", auth),
        ],
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        back_url: crate::urls::BASE.to_owned(),
        active_tab: page
            .req
            .form
            .get("active_tab")
            .unwrap_or("edit1")
            .to_owned(),
        ..FormView::default()
    })
}

/// Settings from the form; an empty secret keeps the saved one.
fn from_form(page: &Page<'_>, saved: &Settings) -> (Settings, Vec<String>) {
    let form = &page.req.form;
    let mut s = saved.clone();
    let mut on: Vec<(i64, usize, &Provider)> = PROVIDERS
        .iter()
        .enumerate()
        .filter(|(_, p)| form.flag(&format!("ON_{}", p.id)))
        .map(|(n, p)| (form.int(&format!("SORT_{}", p.id)).unwrap_or(500), n, p))
        .collect();
    on.sort_by_key(|(sort, n, _)| (*sort, *n));
    let list: Vec<&str> = on.iter().map(|(_, _, p)| p.id).collect();
    s.values.insert("auth_services".into(), list.join(","));
    let mut errors = Vec::new();
    for p in PROVIDERS {
        s.values.insert(
            p.client_option.into(),
            form.text(p.client_option).trim().to_owned(),
        );
        let secret = form.text(p.secret_option).trim().to_owned();
        if !secret.is_empty() {
            s.values.insert(p.secret_option.into(), secret);
        }
    }
    for (code, label) in CUSTOM_OPTIONS {
        let value = form.text(code).trim().to_owned();
        if code.ends_with("_url") && !value.is_empty() && !socserv::valid_endpoint(&value) {
            errors.push(format!(
                "{} {value} — an https:// address is required (http only for localhost).",
                label.trim_end_matches(':')
            ));
        }
        s.values.insert(code.into(), value);
    }
    s.values.insert(
        "allow_registration".into(),
        if form.flag("allow_registration") {
            "Y"
        } else {
            "N"
        }
        .into(),
    );
    for code in [
        "new_user_registration_def_group",
        "group_deny_auth",
        "group_deny_split",
    ] {
        let ids: Vec<&str> = form
            .all(&format!("{code}[]"))
            .into_iter()
            .filter(|v| v.parse::<i64>().is_ok())
            .collect();
        s.values.insert(code.into(), ids.join(","));
    }
    (s, errors)
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    if page.require_main('R').await? < groups::FULL_MODULE {
        return Err(AdminError::Forbidden);
    }
    let root = page.admin.app.root();
    let saved = Settings::load(root);
    if !page.req.is_post() {
        return page.form(&view(page, &saved, Vec::new()).await?).await;
    }
    let (settings, errors) = from_form(page, &saved);
    if !errors.is_empty() {
        return page.form(&view(page, &settings, errors).await?).await;
    }
    settings
        .save(root)
        .map_err(|e| AdminError::Internal(format!("social service settings not saved: {e}")))?;
    page.log(
        socserv::MODULE,
        "options.update",
        "module",
        socserv::MODULE,
        "Module settings",
    )
    .await?;
    Ok(see_other(&format!("{}&saved=Y", url())))
}
