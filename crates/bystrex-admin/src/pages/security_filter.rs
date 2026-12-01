//! "Proactive protection → Proactive filter" (`security_filter.php`): enabling
//! the filter, the reaction to an intrusion attempt and exception page masks.
//! Viewing needs `T` on the `security` module, changing needs `W`.

use axum::response::Response;
use bystrex_db::groups;
use bystrex_db::security_filter::{self, FilterSettings};
use bystrex_db::DbError;
use bystrex_web::security::MODULE;

use super::security::require;
use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls;
use crate::view::{Choice, Field, FormView, Link, Tab};

pub(crate) fn url() -> String {
    format!("{}?lang=ru", urls::page("security_filter.php"))
}

fn view(page: &Page<'_>, s: &FilterSettings, errors: Vec<String>) -> FormView {
    let status = if s.active {
        "Proactive protection is on"
    } else {
        "Proactive protection is off"
    };
    let mut main = vec![
        Field::readonly("State", status),
        Field::new("checkbox", "filter_active", "Proactive filter is on")
            .checked(s.active)
            .hint(
                "Checks URL parameters, form fields, JSON and cookies for SQL injection, \
                 XSS and path or PHP code injection.",
            ),
        Field::readonly(
            "No check",
            "users with the \"Bypass the proactive filter\" right on the \"Proactive protection\" module \
             (and administrators) — when the request carries their session token",
        ),
    ];
    if !s.masks.is_empty() {
        main.insert(1, Field::readonly("", "Exceptions are set."));
    }
    let actions = vec![
        Choice::new("filter", "Make the data safe"),
        Choice::new("clear", "Clear dangerous data"),
        Choice::new("none", "Leave dangerous data as is"),
    ];
    let params = vec![
        Field::new("select", "filter_action", "Active intrusion response")
            .options(actions)
            .value(&s.action)
            .hint(
                "\"Make safe\" breaks a dangerous construct with a space: \
                 \"union sel ect\", \"<scr ipt>\". \"Clear\" replaces the value with an empty string.",
            ),
        Field::new(
            "checkbox",
            "filter_stop",
            "Add the attacker's IP address to the stop list",
        )
        .checked(s.stop)
        .hint(
            "Caution: a visitor tricked into opening a link with an attack \
                 also ends up in the stop list.",
        ),
        Field::new(
            "number",
            "filter_duration",
            "For how many minutes to add to the stop list",
        )
        .value(s.duration.to_string()),
        Field::new("checkbox", "filter_log", "Log the intrusion attempt").checked(s.log),
    ];
    let exceptions = vec![Field::new("textarea", "filter_masks", "Exception masks")
        .value(s.masks.join("\n"))
        .hint("One per line, for example /bitrix/* or */news/*. The filter does not work on these pages.")];
    FormView {
        title: "Proactive filter".into(),
        tabs: vec![
            Tab::new("main", "Proactive filter", main),
            Tab::new("params", "Active response", params),
            Tab::new("exceptions", "Exceptions", exceptions),
        ],
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        links: vec![Link::new("Intrusion log", urls::page("security_log.php"))],
        back_url: urls::page("security_panel.php"),
        active_tab: page.req.query.get("tab").unwrap_or("main").to_owned(),
        ..FormView::default()
    }
}

pub(crate) async fn page(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = require(page, 'T').await? >= groups::FULL_MODULE;
    let current = security_filter::get(page.db).await?;
    if !page.req.is_post() {
        let mut errors = Vec::new();
        if !writable {
            errors.push("Insufficient permissions to edit.".into());
        }
        return page.form(&view(page, &current, errors)).await;
    }
    if !writable {
        return Err(AdminError::Forbidden);
    }
    let form = &page.req.form;
    let duration = form.text("filter_duration");
    let input = FilterSettings {
        active: form.flag("filter_active"),
        action: form.text("filter_action"),
        stop: form.flag("filter_stop"),
        duration: duration.trim().parse().unwrap_or(0),
        log: form.flag("filter_log"),
        masks: form
            .text("filter_masks")
            .lines()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_owned)
            .collect(),
    };
    match security_filter::save(page.db, &input).await {
        Ok(()) => {}
        Err(DbError::InvalidArgument(message)) => {
            return page.form(&view(page, &input, vec![message])).await;
        }
        Err(other) => return Err(other.into()),
    }
    page.admin.app.reload_filter().await;
    let state = if input.active { "on" } else { "off" };
    let text = format!("filter {state}, reaction {}", input.action);
    page.log(MODULE, "filter.settings", "security_filter", 1, &text)
        .await?;
    let to = if form.has("apply") {
        format!("{}&saved=Y", url())
    } else {
        urls::page("security_panel.php")
    };
    Ok(see_other(&to))
}
