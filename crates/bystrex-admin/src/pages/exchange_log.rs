//! "Store → Settings → 1C exchange log" (`exchange_1c_log.php`):
//! exchange sessions and the steps of the selected session. A Bystrex page:
//! the previous system has no exchange log. Read only.

use axum::response::Response;
use bystrex_db::catalog::exchange_log;
use bystrex_db::groups;

use super::currencies::columns;
use super::Page;
use crate::error::AdminError;
use crate::urls;
use crate::view::{Cell, Link, ListView, Row};

/// Permission module: whoever sees the catalog sees the log.
pub(crate) const MODULE: &str = "catalog";
const SESSIONS: u32 = 100;
const STEPS: u32 = 1000;

pub(crate) fn list_url() -> String {
    format!("{}?lang=ru", urls::page("exchange_1c_log.php"))
}

fn session_url(session: &str) -> String {
    format!("{}&session={}", list_url(), urls::enc(session))
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    let modules = &page.site.project.config.modules;
    if !modules.catalog {
        return Err(AdminError::NotFound);
    }
    if groups::module_letter(page.db, &page.viewer.groups, MODULE).await? < 'R' {
        return Err(AdminError::Forbidden);
    }
    bystrex_db::catalog::ensure(page.db).await?;
    let view = match page.req.query.get("session") {
        Some(session) => steps(page, session).await?,
        None => sessions(page).await?,
    };
    page.list(&view).await
}

async fn sessions(page: &Page<'_>) -> Result<ListView, AdminError> {
    let rows = exchange_log::sessions(page.db, SESSIONS)
        .await?
        .into_iter()
        .map(|s| {
            let url = session_url(&s.session);
            let name = if s.session.is_empty() {
                "no session".to_owned()
            } else {
                s.session.clone()
            };
            Row {
                id: s.session,
                cells: vec![
                    Cell::link(name, url.clone()),
                    Cell::text(s.started),
                    Cell::text(s.finished),
                    Cell::text(s.login.unwrap_or_default()),
                    Cell::num(s.steps),
                    Cell::num(s.failures),
                    Cell::text(format!("{}: {}", s.last_mode, s.last_message)),
                ],
                actions: Vec::new(),
                edit_url: Some(url),
            }
        })
        .collect();
    let notice = (!page.site.project.config.modules.exchange_1c)
        .then(|| "The 1C exchange is off: modules.exchange_1c in bystrex.toml.".to_owned());
    Ok(ListView {
        title: "1C exchange log".into(),
        columns: columns(&[
            "Session",
            "Start",
            "End",
            "User",
            "Steps",
            "Errors",
            "Last response",
        ]),
        rows,
        notice,
        ..ListView::default()
    })
}

async fn steps(page: &Page<'_>, session: &str) -> Result<ListView, AdminError> {
    let rows = exchange_log::steps(page.db, session, STEPS)
        .await?
        .into_iter()
        .enumerate()
        .map(|(n, s)| Row {
            id: (n + 1).to_string(),
            cells: vec![
                Cell::text(s.at),
                Cell::text(s.mode),
                Cell::text(s.filename),
                Cell::text(s.status),
                Cell::num(s.repeats),
                Cell::text(s.message),
            ],
            actions: Vec::new(),
            edit_url: None,
        })
        .collect();
    let title = if session.is_empty() {
        "Requests without a session".to_owned()
    } else {
        format!("Exchange session {session}")
    };
    Ok(ListView {
        title,
        buttons: vec![Link::new("All sessions", list_url())],
        columns: columns(&["Time", "Mode", "File", "Result", "Retries", "Response"]),
        rows,
        ..ListView::default()
    })
}
