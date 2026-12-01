//! The compatibility layer for core blocks `bx:menu` and `bx:breadcrumbs`: besides its own
//! data (`items`) the template gets `arResult` and `arParams` in the shape of the
//! `bitrix:menu` and `bitrix:breadcrumb` components.
//! So a template migrated by `bystrex migrate template` from `template.php` works with
//! the same keys. `arResult` strings are escaped: the migrated template outputs
//! them without escaping again, as in Bitrix.

use bystrex_core::Project;
use minijinja::value::{Kwargs, Serde};
use minijinja::{Error, ErrorKind, State, Value};
use serde_json::{json, Map, Value as Json};

use crate::blocks::{render_template, DataSource};

fn invalid(message: String) -> Error {
    Error::new(ErrorKind::InvalidOperation, message)
}

/// The block template folder from the `template` parameter (empty means `.default`).
pub(crate) fn folder(name: &str, kwargs: &Kwargs) -> Result<String, Error> {
    let template: Option<String> = kwargs.get("template")?;
    let template = template.unwrap_or_default();
    bystrex_core::layout::component_folder(name, &template)
        .ok_or_else(|| invalid(format!("invalid block template name: {template:?}")))
}

/// Call parameters as `arParams`: all already validated arguments except `template`.
pub(crate) fn params(kwargs: &Kwargs) -> Result<Map<String, Json>, Error> {
    let mut out = Map::new();
    for key in kwargs.args().filter(|k| *k != "template") {
        let value: Value = kwargs.get(key)?;
        let json = serde_json::to_value(&value).map_err(|e| invalid(e.to_string()))?;
        out.insert(key.to_owned(), json);
    }
    Ok(out)
}

/// The component template folder inside the complex component's template (`bx_parent`):
/// `components/bx/news/.default/bx/news.list/.default` if there is
/// a template there; otherwise the plain `folder`.
pub(crate) fn nested(state: &State, name: &str, folder: &str) -> String {
    let parent = state
        .lookup(PARENT_KEY)
        .and_then(|p| p.as_str().map(str::to_owned));
    let template = folder.rsplit('/').next().unwrap_or_default();
    if let Some(parent) = parent {
        let inner = format!(
            "{parent}/{}/{name}/{template}",
            bystrex_core::layout::CORE_NAMESPACE
        );
        if state
            .env()
            .get_template(&format!("{inner}/template.html"))
            .is_ok()
        {
            return inner;
        }
    }
    folder.to_owned()
}

/// The complex component's page template variable: its template folder.
pub(crate) const PARENT_KEY: &str = "bx_parent";

/// Rendering a component template folder: `result_modifier.js`, template styles and
/// scripts, `arResult`/`arParams`/`templateFolder`, with `extra` on top.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_folder(
    project: &Project,
    source: &dyn DataSource,
    state: &mut State,
    name: &str,
    folder: &str,
    result: Json,
    params: &Json,
    extra: Value,
) -> Result<Value, Error> {
    let file = format!("{folder}/template.html");
    render_folder_file(
        project,
        source,
        state,
        (name, folder, &file),
        result,
        params,
        extra,
    )
}

/// Whether the folder template needs `arResult`: the template references it or includes
/// other templates, or `result_modifier.js` lies next to it. A native Bystrex template
/// on `items` does not pay for Bitrix-shaped data.
pub(crate) fn needs_result(project: &Project, state: &State, folder: &str) -> bool {
    let site_path = state
        .lookup("SITE_TEMPLATE_PATH")
        .and_then(|p| p.as_str().map(str::to_owned))
        .unwrap_or_default();
    let folders = crate::result_modifier::site_folders(&site_path, folder);
    if crate::result_modifier::folder(&project.root, &folders).is_some() {
        return true;
    }
    match state.env().get_template(&format!("{folder}/template.html")) {
        Ok(template) => ["arResult", "include", "extends", "import"]
            .iter()
            .any(|word| template.source().contains(word)),
        Err(_) => true,
    }
}

/// The same as [`render_folder`], with template file `file` (a complex component page).
pub(crate) fn render_folder_file(
    project: &Project,
    source: &dyn DataSource,
    state: &mut State,
    (name, folder, file): (&str, &str, &str),
    result: Json,
    params: &Json,
    extra: Value,
) -> Result<Value, Error> {
    let site_path = state
        .lookup("SITE_TEMPLATE_PATH")
        .and_then(|p| p.as_str().map(str::to_owned))
        .unwrap_or_default();
    let found = crate::result_modifier::folder(
        &project.root,
        &crate::result_modifier::site_folders(&site_path, folder),
    );
    let Some(result) = crate::result_modifier::apply(source, found.as_deref(), result, params)?
    else {
        return Ok(Value::from_safe_string(String::new()));
    };
    let index = crate::migrate_fns::next_include(state, name);
    let url = format!("{site_path}/{folder}");
    if !site_path.split('/').any(|s| s == "..") {
        let dir = project
            .root
            .join(site_path.trim_start_matches('/'))
            .join(folder);
        crate::assets::component(&dir, &url);
    }
    let ctx = minijinja::context! {
        arResult => Value::from(Serde(&result)),
        arParams => Value::from(Serde(params)),
        templateFolder => url,
        bx_component => minijinja::context! {
            name => name,
            area => crate::migrate_fns::area_prefix(name, index),
        },
        ..extra
    };
    render_template(state, file, ctx)
}

pub(crate) fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// The page breadcrumb (`breadcrumbs`) → the breadcrumb component's `arResult`:
/// a `{TITLE, LINK}` list; the page's own section has a link too.
pub(crate) fn chain_result(items: &Value) -> Json {
    let list = serde_json::to_value(items).unwrap_or(Json::Null);
    let rows = list.as_array().map(Vec::as_slice).unwrap_or_default();
    Json::Array(
        rows.iter()
            .map(|r| {
                let text = |k: &str| r.get(k).and_then(Json::as_str).unwrap_or_default();
                let link = match text("link") {
                    "" => text("url"),
                    link => link,
                };
                json!({ "TITLE": escape(text("title")), "LINK": escape(link) })
            })
            .collect(),
    )
}
