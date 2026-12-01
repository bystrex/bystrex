//! Event log (Settings → Tools): who changed what and when.

use axum::response::Response;
use bystrex_db::event_log;

use super::Page;
use crate::error::AdminError;
use crate::view::{Cell, Column, ListView, Row};

/// How many recent records are shown.
const LIMIT: u32 = 200;

fn column(title: &str) -> Column {
    Column {
        title: title.into(),
        sort_url: None,
        sorted: None,
    }
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    page.require_main('R').await?;
    let rows = event_log::recent(page.db, LIMIT)
        .await?
        .into_iter()
        .map(|r| Row {
            id: r.id.to_string(),
            cells: vec![
                Cell::text(r.at),
                Cell::text(r.login.unwrap_or_default()),
                Cell::text(r.module),
                Cell::text(r.action),
                Cell::text(
                    format!("{} {}", r.object_kind, r.object_id)
                        .trim()
                        .to_owned(),
                ),
                Cell::text(r.description),
            ],
            actions: Vec::new(),
            edit_url: None,
        })
        .collect();
    let view = ListView {
        title: "Event log".into(),
        columns: ["Time", "User", "Module", "Event", "Object", "Description"]
            .into_iter()
            .map(column)
            .collect(),
        rows,
        ..ListView::default()
    };
    page.list(&view).await
}
