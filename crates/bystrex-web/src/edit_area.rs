//! Edit mode: a block with parameters gets a frame with the
//! "Block parameters" button. The button leads to an admin dialog that finds the call
//! in the file by the block name and argument values and rewrites it.
//! `{{ edit_area(item) }}` in a template gives an element "Edit" and "Delete" buttons,
//! and an infoblock "Add element". A visitor gets neither frames nor buttons.

use bystrex_core::block_params;
use bystrex_core::Project;
use minijinja::value::Kwargs;
use minijinja::{State, Value};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

use crate::render::PAGE_PREFIX;

/// A request mark: show the page in edit mode. The admin sets it
/// for a user with admin access; the `bx_edit` key in the page data.
#[derive(Debug, Clone, Copy)]
pub struct EditMode;

/// The page data key by which blocks learn about edit mode.
pub const CTX_KEY: &str = "bx_edit";

/// The block parameters dialog address in the admin.
pub const DIALOG: &str = "/bitrix/admin/block_params.php";

/// The element form address in the admin.
pub const ELEMENT_FORM: &str = "/bitrix/admin/iblock_element_edit.php";

/// The file editor address in the admin: pages and include areas.
pub const FILE_FORM: &str = "/bitrix/admin/fileman_html_edit.php";

pub(crate) fn enabled(state: &State) -> bool {
    state.lookup(CTX_KEY).is_some_and(|v| v.is_true())
}

/// The file with the block call from the project root: a page or the site template.
fn source_file(state: &State, project: &Project) -> String {
    let name = state.name();
    match name.strip_prefix(PAGE_PREFIX) {
        Some(page) => page.to_owned(),
        None => format!("{}/{name}", project.template_rel()),
    }
}

fn enc(s: &str) -> String {
    utf8_percent_encode(s, NON_ALPHANUMERIC).to_string()
}

fn attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
}

/// The current page address: the admin returns here after saving.
fn current_path(state: &State) -> String {
    state
        .lookup("request")
        .and_then(|r| r.get_attr("path").ok())
        .and_then(|p| p.as_str().map(str::to_owned))
        .unwrap_or_else(|| "/".to_owned())
}

/// A number by key `key` or, in compatibility layer data, `KEY` (as a string).
fn number(value: &Value, key: &str) -> Option<i64> {
    [key.to_owned(), key.to_ascii_uppercase()]
        .iter()
        .filter_map(|k| value.get_attr(k).ok())
        .find_map(|v| {
            i64::try_from(v.clone())
                .ok()
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        })
        .filter(|n| *n > 0)
}

/// `{{ edit_area(item) }}`: buttons of an element (`id` and `iblock_id`) or an infoblock
/// (`id` without `iblock_id`). Outside edit mode, an empty string.
pub(crate) fn area(state: &State, item: &Value) -> Value {
    if !enabled(state) {
        return Value::from_safe_string(String::new());
    }
    let back = enc(&current_path(state));
    let html = match (number(item, "id"), number(item, "iblock_id")) {
        (Some(id), Some(iblock)) => {
            let url = attr(&format!(
                "{ELEMENT_FORM}?IBLOCK_ID={iblock}&ID={id}&back={back}"
            ));
            let name = ["name", "~NAME"]
                .iter()
                .filter_map(|k| item.get_attr(k).ok())
                .find_map(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            format!(
                "<span class=\"bx-edit-item\"><a href=\"{url}\">Edit</a>\
                 <form method=\"post\" action=\"{url}\" class=\"bx-edit-delete\" \
                 data-bx-confirm=\"Delete \"{}\"?\">\
                 <input type=\"hidden\" name=\"action\" value=\"delete\">\
                 <button type=\"submit\">Delete</button></form></span>",
                attr(&name)
            )
        }
        (Some(iblock), None) => format!(
            "<span class=\"bx-edit-item\"><a href=\"{}\">Add element</a></span>",
            attr(&format!("{ELEMENT_FORM}?IBLOCK_ID={iblock}&back={back}"))
        ),
        _ => String::new(),
    };
    Value::from_safe_string(html)
}

/// Wraps the block output in an edit mode frame. A block without parameters is as is.
pub(crate) fn wrap(
    state: &State,
    project: &Project,
    name: &str,
    kwargs: &Kwargs,
    html: Value,
) -> Value {
    let Some(info) = block_params::info(name) else {
        return html;
    };
    let mut args = serde_json::Map::new();
    for key in kwargs.args() {
        if let Ok(value) = kwargs.peek::<Value>(key) {
            args.insert(
                key.to_owned(),
                serde_json::to_value(&value).unwrap_or_default(),
            );
        }
    }
    let back = current_path(state);
    let href = format!(
        "{DIALOG}?file={}&block={}&args={}&back={}",
        enc(&source_file(state, project)),
        enc(name),
        enc(&serde_json::Value::Object(args).to_string()),
        enc(&back),
    );
    Value::from_safe_string(format!(
        "<div class=\"bx-edit-area\" data-bx-block=\"{}\">\
         <a class=\"bx-edit-area-button\" href=\"{}\">Block parameters \"{}\"</a>{html}</div>",
        attr(info.name),
        attr(&href),
        attr(info.title),
    ))
}

/// The frame of include area `rel` (a path from the project root) with the
/// "Edit area" button. Outside edit mode, the output as is.
pub(crate) fn area_frame(state: &State, rel: &str, html: String) -> Value {
    if !enabled(state) {
        return Value::from_safe_string(html);
    }
    let href = format!(
        "{FILE_FORM}?lang=ru&path={}&back={}",
        enc(rel),
        enc(&current_path(state))
    );
    Value::from_safe_string(format!(
        "<div class=\"bx-edit-area\" data-bx-area=\"{}\">\
         <a class=\"bx-edit-area-button\" href=\"{}\">Edit area</a>{html}</div>",
        attr(rel),
        attr(&href),
    ))
}
