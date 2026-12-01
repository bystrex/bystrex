//! Desktop: recent changes, the task queue, plugin errors, infoblocks.

use axum::response::Response;
use bystrex_db::{elements, event_log, queue};
use minijinja::value::Serde;
use minijinja::{context, Value};
use serde::Serialize;

use super::Page;
use crate::error::AdminError;
use crate::{menu, urls};

#[derive(Serialize)]
struct IblockCount {
    name: String,
    url: String,
    count: u64,
}

#[derive(Serialize)]
struct PluginProblem {
    file: String,
    line: Option<u32>,
    message: String,
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    let mut iblocks = Vec::new();
    for entry in menu::visible_iblocks(page.db, page.site, page.viewer).await? {
        iblocks.push(IblockCount {
            count: elements::count(page.db, entry.id, None).await?,
            url: urls::element_list(entry.id, &entry.type_id),
            name: entry.name,
        });
    }
    let main = bystrex_db::groups::module_letter(page.db, &page.viewer.groups, "main").await?;
    let (log, queue, plugins) = if main >= 'R' {
        let (waiting, failed) = queue::stats(page.db).await?;
        let plugins: Vec<PluginProblem> = page
            .admin
            .app
            .plugin_errors()
            .into_iter()
            .map(|e| PluginProblem {
                file: e.file,
                line: e.line,
                message: e.message,
            })
            .collect();
        (
            event_log::recent(page.db, 10).await?,
            Some(context! { waiting, failed }),
            plugins,
        )
    } else {
        (Vec::new(), None, Vec::new())
    };
    let ctx = context! {
        iblocks => Value::from(Serde(&iblocks)),
        log => Value::from(Serde(&log)),
        queue,
        plugins => Value::from(Serde(&plugins)),
        log_url => urls::page("event_log.php"),
    };
    page.render("desktop.html", "Desktop", ctx).await
}
