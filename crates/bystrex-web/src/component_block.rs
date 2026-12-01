//! Blocks with the compatibility layer: `bx:news.list`, `bx:news.detail`,
//! `bx:search.page` and the complex `bx:news`. Call parameters match the previous system's component,
//! the template gets `arResult` and `arParams` (`compat`).

use bystrex_core::Project;
use minijinja::value::Kwargs;
use minijinja::{Error, ErrorKind, State, Value};
use serde_json::{Map, Value as Json};

use crate::blocks::DataSource;
use crate::compat::PageRequest;

fn attr(state: &State, key: &str) -> String {
    state
        .lookup("request")
        .and_then(|r| r.get_attr(key).ok())
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub fn run(
    project: &Project,
    source: &dyn DataSource,
    state: &mut State,
    name: &str,
    kwargs: &Kwargs,
) -> Result<Value, Error> {
    // `template` is the component template folder, like the second call argument in Bitrix.
    // Inside a complex component, a template nested in its template is looked up first.
    let folder = crate::compat_blocks::folder(name, kwargs)?;
    let folder = crate::compat_blocks::nested(state, name, &folder);
    let given = crate::compat_blocks::params(kwargs)?;
    kwargs.assert_all_used()?;
    let (path, query, post) = (
        attr(state, "path"),
        attr(state, "query"),
        attr(state, "post"),
    );
    let request = PageRequest {
        path: &path,
        query: &query,
        post: &post,
    };
    let data = source
        .component(project, name, &given, &request)
        .map_err(|e| Error::new(ErrorKind::InvalidOperation, e))?;
    let Some(data) = data else {
        return Ok(Value::from_safe_string(not_found(name, &given)));
    };
    if name == "search.title" {
        return search_title(project, source, state, &folder, data);
    }
    crate::component_effects::apply(name, &data.params, &data.result);
    let mut result = data.result;
    // The template folder from the site root: images and the search template's `chain_template`.
    if let (Json::Object(map), "search.page") = (&mut result, name) {
        let path = format!("{}/{folder}", project.template_path().trim_end_matches('/'));
        map.insert("FOLDER_PATH".into(), Json::String(path));
    }
    let params = Json::Object(data.params);
    crate::compat_blocks::render_folder(
        project,
        source,
        state,
        name,
        &folder,
        result,
        &params,
        minijinja::context! {},
    )
}

/// Our own suggestion script with the public name `JCTitleSearch`.
const TITLE_SEARCH_JS: &str = include_str!("../templates/search.title.js");

/// The folder of the built-in `bx:search.title` template.
pub(crate) const TITLE_DEFAULT: &str = "components/bx/search.title/.default";

/// `bx:search.title`: a form with the suggestion script; on a suggestion request
/// (`ajax_call=y`) the whole page is replaced with the block's `ajax` template.
fn search_title(
    project: &Project,
    source: &dyn DataSource,
    state: &mut State,
    folder: &str,
    data: crate::compat::ComponentData,
) -> Result<Value, Error> {
    let params = Json::Object(data.params);
    let Some(page) = data.page else {
        let form = crate::compat_blocks::render_folder(
            project,
            source,
            state,
            "search.title",
            folder,
            data.result,
            &params,
            minijinja::context! {},
        )?;
        let script = match crate::assets::first("search.title.js") {
            true => format!("<script>{TITLE_SEARCH_JS}</script>"),
            false => String::new(),
        };
        return Ok(Value::from_safe_string(format!("{script}{form}")));
    };
    let html = if page.is_empty() {
        String::new()
    } else {
        let own = format!("{folder}/{page}.html");
        let file = if state.env().get_template(&own).is_ok() {
            own
        } else {
            format!("{TITLE_DEFAULT}/{page}.html")
        };
        crate::compat_blocks::render_folder_file(
            project,
            source,
            state,
            ("search.title", folder, &file),
            data.result,
            &params,
            minijinja::context! {},
        )?
        .to_string()
    };
    crate::assets::restart(html);
    Ok(Value::from_safe_string(String::new()))
}

/// The folder of the built-in complex `bx:news` template.
pub(crate) const NEWS_DEFAULT: &str = "components/bx/news/.default";

/// The complex `bx:news`: the template page by address (`compat::news_route`),
/// its `<page>.html` file is in the template folder, otherwise built-in. Simple
/// components on the page look for their templates inside the complex one's folder first.
pub fn run_complex(
    project: &Project,
    source: &dyn DataSource,
    state: &mut State,
    kwargs: &Kwargs,
) -> Result<Value, Error> {
    let folder = crate::compat_blocks::folder("news", kwargs)?;
    let given = crate::compat_blocks::params(kwargs)?;
    kwargs.assert_all_used()?;
    let (path, query) = (attr(state, "path"), attr(state, "query"));
    let request = PageRequest {
        path: &path,
        query: &query,
        post: "",
    };
    let data = source
        .component(project, "news", &given, &request)
        .map_err(|e| Error::new(ErrorKind::InvalidOperation, e))?;
    let Some(data) = data else {
        return Ok(Value::from_safe_string(String::new()));
    };
    // The address in the component folder matched nothing: there is no page.
    let Some(page) = data.page.as_deref() else {
        crate::assets::effect(|e| {
            e.not_found = true;
            e.show_404 = true;
        });
        return Ok(Value::from_safe_string(String::new()));
    };
    let own = format!("{folder}/{page}.html");
    let file = if state.env().get_template(&own).is_ok() {
        own
    } else {
        let builtin = format!("{NEWS_DEFAULT}/{page}.html");
        if state.env().get_template(&builtin).is_err() {
            // RSS and other pages without a template: no such page on the site.
            crate::assets::effect(|e| {
                e.not_found = true;
                e.show_404 = true;
            });
            return Ok(Value::from_safe_string(String::new()));
        }
        builtin
    };
    let params = Json::Object(data.params);
    let extra = minijinja::context! { bx_parent => folder.clone() };
    crate::compat_blocks::render_folder_file(
        project,
        source,
        state,
        ("news", &folder, &file),
        data.result,
        &params,
        extra,
    )
}

/// The detail record or section was not found: a message
/// in place of the component and 404 flags for the response.
fn not_found(name: &str, given: &Map<String, Json>) -> String {
    let flag = |key: &str| given.get(key).and_then(Json::as_str) == Some("Y");
    let (status, show) = (flag("SET_STATUS_404"), flag("SHOW_404"));
    crate::assets::effect(|e| {
        e.not_found |= status;
        e.show_404 |= show;
    });
    let message = given
        .get("MESSAGE_404")
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|m| !m.is_empty());
    let fallback = if name == "news.list" {
        "Section not found"
    } else {
        "Element not found"
    };
    format!(
        "<p><span class=\"errortext\">{}</span></p>",
        message_html(message.unwrap_or(fallback))
    )
}

/// The text is escaped; line breaks and `<br>` become `<br />`, ready entities
/// (`&amp;nbsp;` after escaping) work again.
fn message_html(text: &str) -> String {
    let escaped = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;");
    escaped
        .replace("&lt;br /&gt;", "\n")
        .replace("&lt;br/&gt;", "\n")
        .replace("&lt;br&gt;", "\n")
        .replace("\r\n", "\n")
        .replace('\n', "<br />")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::message_html;

    #[test]
    fn message_keeps_entities_and_breaks_only() {
        assert_eq!(
            message_html("A&nbsp;B<br>C\nD <script>x</script>"),
            "A&nbsp;B<br />C<br />D &lt;script&gt;x&lt;/script&gt;"
        );
        // An entity does not build a tag: `&lt;` stays text.
        assert_eq!(message_html("&lt;b&gt;"), "&lt;b&gt;");
    }
}
