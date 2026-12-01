//! MCP tools: descriptions for `tools/list` and execution of `tools/call`.

use std::path::Path;

use bystrex_core::events::{is_sync, Module, EVENTS};
use bystrex_web::{probe::probe, AppState};
use serde_json::{json, Value};

/// How many characters of HTML `render_page` returns by default.
const DEFAULT_MAX_CHARS: usize = 100_000;

pub(crate) fn list() -> Value {
    json!([
        {
            "name": "get_schema",
            "description": "Site schema: settings, infoblocks with fields, properties and SEF masks, \
                            reference tables, pages and menus. The iblock parameter limits it to one infoblock.",
            "inputSchema": {
                "type": "object",
                "properties": { "iblock": { "type": "string", "description": "infoblock code" } },
            },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "check",
            "description": "Project check, like `bystrex check`: config, schema, templates \
                            (trial render), plugins, database drift, redirects. \
                            Diagnostics with a BXnnn code, file, line and hint.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "render_page",
            "description": "GET a site page: status, time, type, redirect and HTML. \
                            Template errors in detail, as in `bystrex dev`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "a path with parameters: /news/?PAGEN_1=2" },
                    "max_chars": { "type": "integer", "description": "truncate the HTML; 100000 by default" },
                },
                "required": ["path"],
            },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "list_events",
            "description": "Plugin events: the loop (sync — before the action, async — after, \
                            through the queue), the matching Bitrix events, whether they are on, \
                            which plugins subscribe; plugin load errors and the queue state.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "exchange_log",
            "description": "1C exchange log: recent sessions (start, end, user, \
                            steps, errors, last response). With the session parameter, the session's \
                            steps: mode, file, result and the site response.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session": { "type": "string", "description": "a session from the list; an empty string means requests without a session" },
                },
            },
            "annotations": { "readOnlyHint": true },
        },
    ])
}

/// `None` means there is no such tool; `Err` means the tool failed.
pub(crate) async fn call(
    root: &Path,
    state: &AppState,
    name: &str,
    args: &Value,
) -> Option<Result<Value, String>> {
    Some(match name {
        "get_schema" => get_schema(state, args).await,
        "check" => serde_json::to_value(bystrex_web::check(root).await).map_err(|e| e.to_string()),
        "render_page" => render_page(state, args).await,
        "list_events" => list_events(state).await,
        "exchange_log" => exchange_log(state, args).await,
        _ => return None,
    })
}

async fn get_schema(state: &AppState, args: &Value) -> Result<Value, String> {
    let site = state.site().await;
    let project = &site.project;
    let db_id = |index: usize| {
        site.iblock_ids
            .iter()
            .find(|(_, i)| **i == index)
            .map(|(id, _)| *id)
    };
    let iblock = |index: usize| {
        let mut value = serde_json::to_value(&project.iblocks[index]).unwrap_or_default();
        value["id"] = json!(db_id(index));
        value["file"] = json!(project.iblocks[index].file);
        value
    };
    if let Some(code) = args["iblock"].as_str() {
        let index = project
            .iblocks
            .iter()
            .position(|i| i.code() == code)
            .ok_or_else(|| {
                format!("no infoblock {code}; get_schema without parameters lists the codes")
            })?;
        return Ok(iblock(index));
    }
    let pages: Vec<Value> = project
        .pages
        .iter()
        .map(|p| json!({"url": p.url, "file": p.file, "title": p.title}))
        .collect();
    Ok(json!({
        "site": project.config.site(),
        "modules": project.config.modules,
        "search": project.config.search,
        "iblocks": (0..project.iblocks.len()).map(iblock).collect::<Vec<_>>(),
        "references": project.references,
        "pages": pages,
        "menus": project.menus,
    }))
}

async fn render_page(state: &AppState, args: &Value) -> Result<Value, String> {
    let path = args["path"]
        .as_str()
        .ok_or("the path parameter is required")?;
    let max = args["max_chars"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(DEFAULT_MAX_CHARS);
    let mut page = probe(state, path).await.map_err(|e| e.to_string())?;
    let total = page.body.chars().count();
    if total > max {
        page.body = page.body.chars().take(max).collect();
    }
    let mut value = serde_json::to_value(&page).map_err(|e| e.to_string())?;
    value["truncated"] = json!(total > max);
    Ok(value)
}

async fn list_events(state: &AppState) -> Result<Value, String> {
    let site = state.site().await;
    let modules = &site.project.config.modules;
    let plugins = state.plugin_events();
    let events: Vec<Value> = EVENTS
        .iter()
        .map(|def| {
            let (module, enabled) = match def.module {
                None => (None, true),
                Some(Module::Catalog) => (Some("catalog"), modules.catalog),
                Some(Module::Shop) => (Some("shop"), modules.shop),
            };
            let subscribed: Vec<&str> = plugins
                .iter()
                .filter(|(_, events)| events.iter().any(|e| e == def.name))
                .map(|(file, _)| file.as_str())
                .collect();
            json!({
                "name": def.name,
                "contour": if is_sync(def.name) { "sync" } else { "async" },
                "bitrix": def.bitrix,
                "module": module,
                "enabled": enabled,
                "plugins": subscribed,
            })
        })
        .collect();
    let errors: Vec<String> = state
        .plugin_errors()
        .iter()
        .map(ToString::to_string)
        .collect();
    let (pending, failed) = bystrex_db::queue::stats(state.db())
        .await
        .map_err(|e| e.to_string())?;
    Ok(json!({
        "events": events,
        "plugin_errors": errors,
        "queue": { "pending": pending, "failed": failed },
    }))
}

async fn exchange_log(state: &AppState, args: &Value) -> Result<Value, String> {
    use bystrex_db::catalog::{self, exchange_log};
    let db = state.db();
    if !state.site().await.project.config.modules.catalog {
        return Err("the \"Catalog\" module is off: modules.catalog in bystrex.toml".into());
    }
    catalog::ensure(db).await.map_err(|e| e.to_string())?;
    let text = |e: bystrex_db::DbError| e.to_string();
    // An MCP structured result is an object, so lists are wrapped.
    Ok(match args["session"].as_str() {
        Some(session) => {
            let steps = exchange_log::steps(db, session, 1000).await.map_err(text)?;
            json!({ "session": session, "steps": steps })
        }
        None => json!({ "sessions": exchange_log::sessions(db, 100).await.map_err(text)? }),
    })
}
