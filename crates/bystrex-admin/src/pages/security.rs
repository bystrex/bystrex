//! "Settings → Proactive protection": the security panel
//! (`security_panel.php`) and the intrusion log (`security_log.php`). The stop list is
//! in `stop_list.rs`. Permissions are the `security` module: T to view, W to change.

use std::time::{Duration, SystemTime};

use axum::response::Response;
use bystrex_db::{backup, event_log, groups, stop_list};
use bystrex_web::security::MODULE;
use bystrex_web::Mode;

use super::Page;
use crate::error::AdminError;
use crate::urls;
use crate::view::{Cell, Column, Link, ListView, Row};

/// How many recent hits the log shows.
const LOG_LIMIT: u32 = 300;
/// A database backup older than this triggers a warning.
const BACKUP_AGE: Duration = Duration::from_secs(7 * 24 * 3600);

pub(crate) async fn require(page: &Page<'_>, need: char) -> Result<char, AdminError> {
    let have = groups::module_letter(page.db, &page.viewer.groups, MODULE).await?;
    if have < need {
        return Err(AdminError::Forbidden);
    }
    Ok(have)
}

/// Menu items: label and address.
pub(crate) fn urls(full: bool) -> Vec<(&'static str, String)> {
    let mut out = vec![
        ("Security panel", urls::page("security_panel.php")),
        ("Proactive filter", super::security_filter::url()),
        ("Intrusion log", urls::page("security_log.php")),
    ];
    if full {
        out.insert(2, ("Stop list", super::stop_list::list_url()));
    }
    out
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

/// A panel check: name, whether it is fine, explanation.
struct Check(&'static str, bool, String);

async fn checks(page: &Page<'_>) -> Result<Vec<Check>, AdminError> {
    let project = &page.site.project;
    let config = &project.config;
    let security = &config.security;
    let mut out = Vec::new();
    let serve = page.admin.app.mode() == Mode::Serve;
    out.push(Check(
        "Run mode",
        serve,
        if serve {
            "bystrex serve".into()
        } else {
            "the server runs in development mode: visitors see detailed errors".into()
        },
    ));
    let https = config.site().base_url.starts_with("https://");
    out.push(Check(
        "Site address over HTTPS",
        https,
        format!("site.base_url = \"{}\"", config.site().base_url),
    ));
    out.push(Check(
        "Security headers",
        security.headers,
        if security.headers {
            "nosniff, Referrer-Policy, X-Frame-Options".into()
        } else {
            "off: security.headers = false".into()
        },
    ));
    let filter = bystrex_db::security_filter::get(page.db).await?;
    out.push(Check(
        "Proactive filter",
        filter.active,
        if filter.active {
            format!("on, reaction: {}", filter.action)
        } else {
            "off: SQL injection and XSS in requests are not checked".into()
        },
    ));
    let limits = security.form_limit > 0 && security.login_limit > 0;
    out.push(Check(
        "Rate limiting",
        limits,
        format!(
            "web forms: {} per minute, admin sign-in: {} per minute (0 means no limit)",
            security.form_limit, security.login_limit
        ),
    ));
    // Behind a proxy without trusted_proxies all visitors look like one address.
    let forwarded = page.req.headers.contains_key("x-forwarded-for");
    let proxy_ok = !forwarded || !security.trusted_proxies.is_empty();
    out.push(Check(
        "Visitor address behind a proxy",
        proxy_ok,
        if proxy_ok {
            format!("trusted proxies: {}", security.trusted_proxies.join(", "))
                .trim_end_matches(": ")
                .to_owned()
        } else {
            "the request came through a proxy, but security.trusted_proxies is empty: \
             limits and the stop list see the proxy address"
                .into()
        },
    ));
    out.push(Check(
        "Metrics",
        !config.server.metrics,
        if config.server.metrics {
            "the /metrics address is open — close it on the proxy".into()
        } else {
            "off".into()
        },
    ));
    let newest = backup::list(&project.root)
        .iter()
        .filter_map(|b| {
            std::fs::metadata(backup::dir(&project.root).join(&b.name))
                .and_then(|m| m.modified())
                .ok()
        })
        .max();
    let fresh = newest
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < BACKUP_AGE);
    out.push(Check(
        "Backups",
        fresh,
        if fresh {
            "there is a database backup less than a week old".into()
        } else {
            "no database backup less than a week old: Tools → Backup".into()
        },
    ));
    let errors = page.admin.app.plugin_errors();
    out.push(Check(
        "Site code and modules",
        errors.is_empty(),
        match errors.first() {
            None => "loaded without errors".into(),
            Some(error) => format!("errors: {}; first: {error}", errors.len()),
        },
    ));
    let rules = stop_list::active(page.db).await?.len();
    out.push(Check("Stop list", true, format!("active rules: {rules}")));
    Ok(out)
}

pub(crate) async fn panel(page: &Page<'_>) -> Result<Response, AdminError> {
    let full = require(page, 'T').await? >= groups::FULL_MODULE;
    let checks = checks(page).await?;
    let problems = checks.iter().filter(|c| !c.1).count();
    let rows = checks
        .into_iter()
        .enumerate()
        .map(|(n, Check(title, ok, detail))| Row {
            id: n.to_string(),
            cells: vec![
                Cell::text(title),
                Cell::text(if ok { "OK" } else { "warning" }),
                Cell::text(detail),
            ],
            actions: Vec::new(),
            edit_url: None,
        })
        .collect();
    let buttons = urls(full)
        .into_iter()
        .skip(1)
        .map(|(title, url)| Link::new(title, url))
        .collect();
    let view = ListView {
        title: "Security panel".into(),
        buttons,
        columns: columns(&["Check", "State", "Explanation"]),
        rows,
        notice: Some(if problems == 0 {
            "All checks passed.".into()
        } else {
            format!("Need attention: {problems}. Settings are in the [security] section of bystrex.toml.")
        }),
        ..ListView::default()
    };
    page.list(&view).await
}

pub(crate) async fn log(page: &Page<'_>) -> Result<Response, AdminError> {
    require(page, 'T').await?;
    let rows = event_log::recent_in(page.db, Some(MODULE), LOG_LIMIT)
        .await?
        .into_iter()
        .map(|r| {
            let what = match r.action.as_str() {
                "stop_list" => "Stop list",
                "form" => "Form submission rate",
                "login" => "Sign-in rate",
                "form.origin" => "Form from another site",
                "filter.sql" => "Proactive filter: SQL injection",
                "filter.xss" => "Proactive filter: XSS",
                "filter.php" => "Proactive filter: path or PHP",
                other => other,
            };
            Row {
                id: r.id.to_string(),
                cells: vec![
                    Cell::text(r.at),
                    Cell::text(r.object_id),
                    Cell::text(what),
                    Cell::text(r.description),
                ],
                actions: Vec::new(),
                edit_url: None,
            }
        })
        .collect();
    let view = ListView {
        title: "Intrusion log".into(),
        columns: columns(&["Time", "Address", "Trigger", "Description"]),
        rows,
        notice: Some("One trigger per address and reason per minute.".into()),
        ..ListView::default()
    };
    page.list(&view).await
}
