//! A site's own components: `{{ block("acme:promo", COUNT="3") }}`.
//!
//! `local/components/acme/promo/component.js` declares `bystrex.component`:
//! the function gets the call parameters (`arParams`) and returns `arResult`.
//! The template is looked up as in Bitrix: first in the site template
//! (`components/acme/promo/<template>/template.html`, then in `.default`),
//! then in the component folder (`templates/<template>/template.html`).

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use bystrex_core::layout::{self, DEFAULT_COMPONENT_TEMPLATE};
use bystrex_js::Plugin;
use minijinja::value::{Kwargs, Serde};
use minijinja::{Error, ErrorKind, State, Value};
use serde_json::{Map, Value as Json};

use crate::blocks::{render_template, DataSource};
use crate::result_modifier;

/// Loaded components: `acme:promo` → plugin. Replaced when the code reloads.
pub(crate) type Registry = Arc<RwLock<HashMap<String, Arc<Plugin>>>>;

/// Site code called by template blocks: own components (`ns:name`) and
/// `result_modifier.js` handlers (the template folder from the project root).
#[derive(Clone, Default)]
pub(crate) struct Scripts {
    pub components: Registry,
    pub modifiers: Registry,
}

/// The template name prefix from an own component's folder (template loader, `render`).
pub(crate) const OWN_PREFIX: &str = "@own/";

fn invalid(message: String) -> Error {
    Error::new(ErrorKind::InvalidOperation, message)
}

/// Calling a component and the data for the template. `None` means no component with that name.
pub(crate) fn call(
    registry: &Registry,
    handle: &tokio::runtime::Handle,
    name: &str,
    params: &Json,
) -> Option<Result<Json, String>> {
    let plugin = registry
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(name)
        .cloned()?;
    Some(handle.block_on(plugin.component(params)))
}

pub(crate) fn run(
    project: &bystrex_core::Project,
    source: &dyn DataSource,
    state: &mut State,
    name: &str,
    kwargs: &Kwargs,
) -> Result<Value, Error> {
    let (ns, local) = layout::own_component(name)
        .ok_or_else(|| invalid(format!("invalid component name: {name:?}")))?;
    let template: Option<String> = kwargs.get("template")?;
    let template = template
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| DEFAULT_COMPONENT_TEMPLATE.to_owned());
    // The template name is one path part: the same check as for core component templates.
    if layout::component_folder(local, &template).is_none() {
        return Err(invalid(format!(
            "invalid component template name: {template:?}"
        )));
    }
    let mut params = Map::new();
    for key in kwargs.args().filter(|k| *k != "template") {
        let value: Value = kwargs.get(key)?;
        let json = serde_json::to_value(&value).map_err(|e| invalid(e.to_string()))?;
        params.insert(key.to_owned(), json);
    }
    kwargs.assert_all_used()?;
    let params = Json::Object(params);
    let result = match source.own_component(name, &params) {
        Some(Ok(result)) => result,
        Some(Err(error)) => return Err(invalid(format!("component {name}: {error}"))),
        None => {
            return Err(invalid(format!(
                "component {name} not found: no file {}/{}",
                layout::own_component_dir(ns, local),
                layout::COMPONENT_FILE
            )))
        }
    };
    // The `bystrex check` trial render: the component exists, there is no data, the template is not rendered
    // (a real component cannot return `null`: the environment requires an object).
    if result.is_null() {
        return Ok(Value::from_safe_string(String::new()));
    }
    // The `result_modifier.js` handler of the folder the loader takes the template from.
    let site_path = state
        .lookup("SITE_TEMPLATE_PATH")
        .and_then(|p| p.as_str().map(str::to_owned))
        .unwrap_or_default();
    let mut folders =
        result_modifier::site_folders(&site_path, &format!("components/{ns}/{local}/{template}"));
    folders.push(format!(
        "{}/templates/{template}",
        layout::own_component_dir(ns, local)
    ));
    let found = result_modifier::folder(&project.root, &folders);
    let Some(result) = result_modifier::apply(source, found.as_deref(), result, &params)? else {
        return Ok(Value::from_safe_string(String::new()));
    };
    let site_template = format!("components/{ns}/{local}/{template}/template.html");
    let own_template = format!("{OWN_PREFIX}{ns}/{local}/{template}/template.html");
    let path = match state.env().get_template(&site_template) {
        Ok(_) => site_template,
        Err(e) if e.kind() == ErrorKind::TemplateNotFound => own_template,
        Err(e) => return Err(e),
    };
    let ctx = minijinja::context! {
        arResult => Value::from(Serde(&result)),
        arParams => Value::from(Serde(&params)),
        bx_component => minijinja::context! { name => name },
    };
    render_template(state, &path, ctx)
}
