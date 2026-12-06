//! Blocks are core components `bx:<name>`: a data provider in the core and the template
//! `components/bx/<name>/.default/template.html` in the site template folder.
//!
//! A call from a template: `{{ block("iblock.list", iblock="news", limit=3) }}`.

use std::sync::Arc;

use bystrex_core::core_blocks;
use bystrex_core::menu::MenuItem;
use bystrex_core::Project;
use bystrex_db::{elements, iblocks, sections, Db};
use minijinja::value::{Kwargs, Serde};
use minijinja::{Error, ErrorKind, State, Value};
use serde_json::{json, Map, Value as Json};

use crate::compat::{ComponentData, PageRequest};
use crate::compat_blocks;
use crate::edit_area;
use crate::view::{element_json, section_json};

/// Where blocks get data: from the database (server) or from a sample (`bystrex check`).
pub trait DataSource: Send + Sync + 'static {
    fn elements(&self, iblock: &str, limit: u32) -> Result<Vec<Json>, String>;
    fn sections(&self, iblock: &str) -> Result<Vec<Json>, String>;
    /// Infoblock sections for a menu (`sections` in the menu file): items with
    /// `FROM_IBLOCK`, as in `bitrix:menu.sections`. Without a database, empty.
    fn menu_sections(&self, _iblock: &str, _depth: usize) -> Result<Vec<MenuItem>, String> {
        Ok(Vec::new())
    }
    /// The infoblock number in the database, for the edit mode "Add element" button.
    fn iblock_id(&self, _iblock: &str) -> Option<i64> {
        None
    }
    /// Component data with the compatibility layer (`compat`); `None` means the record
    /// was not found. Without a database, an empty list.
    fn component(
        &self,
        _project: &Project,
        name: &str,
        given: &Map<String, Json>,
        request: &PageRequest<'_>,
    ) -> Result<Option<ComponentData>, String> {
        if name == "news" {
            return Ok(Some(crate::compat::news_offline(given, request)));
        }
        if name == "search.page" {
            return Ok(Some(crate::compat::search_offline(given)));
        }
        if name == "search.title" {
            return Ok(Some(crate::compat::search_title_offline(given)));
        }
        if name != "news.list" {
            return Ok(None);
        }
        let params = crate::compat::params::normalize(name, given);
        let result = json!({ "ITEMS": [], "ELEMENTS": [], "SECTION": false, "NAV_STRING": "" });
        Ok(Some(ComponentData {
            result,
            params,
            page: None,
        }))
    }
    /// A site's own component: `arResult` by parameters; `None` means no such component.
    fn own_component(&self, _name: &str, _params: &Json) -> Option<Result<Json, String>> {
        None
    }
    /// `arResult` after `result_modifier.js` of template folder `folder`; `None` means
    /// the handler exists but is not called (trial render).
    fn modify(&self, _folder: &str, result: Json, _params: &Json) -> Result<Option<Json>, String> {
        Ok(Some(result))
    }
}

/// Data from the database. Templates render in a blocking thread (`spawn_blocking`),
/// so queries run through `Handle::block_on`.
pub struct DbSource {
    pub db: Db,
    pub handle: tokio::runtime::Handle,
    pub(crate) scripts: crate::own_component::Scripts,
    /// The site search index for `bx:search.page`.
    pub search: Option<Arc<bystrex_search::SearchIndex>>,
}

impl DataSource for DbSource {
    fn own_component(&self, name: &str, params: &Json) -> Option<Result<Json, String>> {
        crate::own_component::call(&self.scripts.components, &self.handle, name, params)
    }

    fn modify(&self, folder: &str, result: Json, params: &Json) -> Result<Option<Json>, String> {
        let modifiers = &self.scripts.modifiers;
        crate::result_modifier::call(modifiers, &self.handle, folder, result, params).map(Some)
    }

    fn elements(&self, iblock: &str, limit: u32) -> Result<Vec<Json>, String> {
        self.handle.block_on(async {
            let Some(row) = iblocks::by_code(&self.db, iblock).await.map_err(text)? else {
                return Ok(Vec::new());
            };
            let rows = elements::list(&self.db, row.id, None, limit, 0)
                .await
                .map_err(text)?;
            Ok(rows.iter().map(element_json).collect())
        })
    }

    fn iblock_id(&self, iblock: &str) -> Option<i64> {
        self.handle
            .block_on(iblocks::by_code(&self.db, iblock))
            .ok()
            .flatten()
            .map(|row| row.id)
    }

    fn component(
        &self,
        project: &Project,
        name: &str,
        given: &Map<String, Json>,
        request: &PageRequest<'_>,
    ) -> Result<Option<ComponentData>, String> {
        self.handle
            .block_on(crate::compat::component(
                &self.db,
                project,
                self.search.as_deref(),
                name,
                given,
                request,
            ))
            .map_err(text)
    }

    fn sections(&self, iblock: &str) -> Result<Vec<Json>, String> {
        self.handle.block_on(async {
            let Some(row) = iblocks::by_code(&self.db, iblock).await.map_err(text)? else {
                return Ok(Vec::new());
            };
            let rows = sections::children(&self.db, row.id, None)
                .await
                .map_err(text)?;
            Ok(rows.iter().map(section_json).collect())
        })
    }

    fn menu_sections(&self, iblock: &str, depth: usize) -> Result<Vec<MenuItem>, String> {
        self.handle.block_on(async {
            let Some(row) = iblocks::by_code(&self.db, iblock).await.map_err(text)? else {
                return Ok(Vec::new());
            };
            let tree = sections::tree(&self.db, row.id).await.map_err(text)?;
            Ok(crate::menu_sections::items(&tree, depth))
        })
    }
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub use bystrex_core::core_blocks::BLOCKS;

pub(crate) fn invalid(message: String) -> Error {
    Error::new(ErrorKind::InvalidOperation, message)
}

/// Builds the `block(...)` function for the template environment.
pub fn block_function(
    project: Arc<Project>,
    source: Arc<dyn DataSource>,
) -> impl Fn(&mut State, String, Kwargs) -> Result<Value, Error> + Send + Sync + 'static {
    move |state, name: String, kwargs| {
        let html = run(&project, source.as_ref(), &mut *state, &name, &kwargs)?;
        Ok(if edit_area::enabled(state) {
            edit_area::wrap(state, &project, &name, &kwargs, html)
        } else {
            html
        })
    }
}

fn run(
    project: &Project,
    source: &dyn DataSource,
    state: &mut State,
    name: &str,
    kwargs: &Kwargs,
) -> Result<Value, Error> {
    {
        // `bx:menu` and `bitrix:menu` are the same as `menu`; `bitrix:breadcrumb` is `breadcrumbs`.
        let name = match core_blocks::resolve(name) {
            Some(block) => {
                accept_bitrix_params(block, kwargs)?;
                block.to_owned()
            }
            None => bystrex_core::layout::core_component(name).to_owned(),
        };
        let data = match name.as_str() {
            "menu" => return crate::compat_menu::menu(project, source, state, kwargs),
            "main.include" => return crate::include_area::render(project, state, kwargs),
            // The filter and search take page data: the block can be placed in any template
            // where it exists, and without it the block is empty.
            "iblock.filter" => {
                kwargs.assert_all_used()?;
                let filter = state
                    .lookup("filter")
                    .filter(|f| !f.is_none() && !f.is_undefined());
                let Some(filter) = filter else {
                    return Ok(Value::from_safe_string(String::new()));
                };
                return render_block(state, &name, minijinja::context! { filter });
            }
            "search" => {
                kwargs.assert_all_used()?;
                let Some(url) = &project.config.search.url else {
                    return Ok(Value::from_safe_string(String::new()));
                };
                let query = state
                    .lookup("search")
                    .and_then(|s| s.get_attr("query").ok())
                    .filter(|q| !q.is_undefined())
                    .unwrap_or_else(|| Value::from(""));
                return render_block(state, &name, minijinja::context! { url, query });
            }
            "form" => {
                // `WEB_FORM_ID` is a migrated `bitrix:form.result.new`: a code or the previous ID.
                let code: Option<String> = kwargs.get("name")?;
                let legacy: Option<Value> = kwargs.get("WEB_FORM_ID")?;
                kwargs.assert_all_used()?;
                let key = code
                    .or_else(|| legacy.map(|v| v.to_string()))
                    .unwrap_or_default();
                let (code, form) =
                    bystrex_core::forms::find(&project.forms, &key).ok_or_else(|| {
                        invalid(format!(
                            "web form \"{key}\" not found: no file forms/{key}.toml"
                        ))
                    })?;
                let page = state
                    .lookup(crate::forms::CTX_KEY)
                    .and_then(|v| serde_json::to_value(&v).ok());
                let data = crate::forms::block_data(code, form, page.as_ref());
                return render_block(state, &name, Value::from(Serde(&data)));
            }
            "socserv.auth.form" => {
                kwargs.assert_all_used()?;
                let request = state.lookup("request").unwrap_or_default();
                let attr = |key: &str| {
                    request
                        .get_attr(key)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_owned))
                        .unwrap_or_default()
                };
                let data = crate::socserv_block::data(&project.root, &attr("path"), &attr("query"));
                if data["services"].as_array().is_none_or(Vec::is_empty) && data["error"].is_null()
                {
                    return Ok(Value::from_safe_string(String::new()));
                }
                return render_block(state, &name, Value::from(Serde(&data)));
            }
            "breadcrumbs" => {
                let items = crate::chain::merge(state.lookup("breadcrumbs").unwrap_or_default());
                let folder = compat_blocks::folder(&name, kwargs)?;
                kwargs.assert_all_used()?;
                let params = Json::Object(compat_blocks::params(kwargs)?);
                let result = if compat_blocks::needs_result(project, state, &folder) {
                    compat_blocks::chain_result(&items)
                } else {
                    Json::Array(Vec::new())
                };
                let ld = crate::jsonld::breadcrumbs(state, &items).unwrap_or_default();
                let extra = minijinja::context! { items };
                let html = compat_blocks::render_folder(
                    project, source, state, &name, &folder, result, &params, extra,
                )?;
                return Ok(Value::from_safe_string(format!("{html}{ld}")));
            }
            "iblock.list" | "iblock.sections" => {
                let code: String = kwargs.get("iblock")?;
                let schema = project.iblock(&code).ok_or_else(|| {
                    invalid(format!("infoblock \"{code}\" is not described in schema/"))
                })?;
                let iblock = json!({
                    "id": source.iblock_id(&code),
                    "code": code,
                    "name": schema.header.name,
                    "url": project
                        .iblocks
                        .iter()
                        .position(|s| s.code() == code)
                        .and_then(|i| crate::site::list_url(project, i)),
                });
                if name == "iblock.list" {
                    let limit: Option<u32> = kwargs.get("limit")?;
                    let items = source
                        .elements(&code, limit.unwrap_or(10).clamp(1, 500))
                        .map_err(invalid)?;
                    json!({ "iblock": iblock, "elements": items })
                } else {
                    let items = source.sections(&code).map_err(invalid)?;
                    json!({ "iblock": iblock, "sections": items })
                }
            }
            "main.share" => return crate::share_block::run(state, kwargs),
            "sale.basket.basket" | "sale.basket.basket.line" | "sale.order.ajax" => {
                crate::shop::block_data(state)
            }
            "news.list" | "news.detail" | "search.page" | "search.title" => {
                return crate::component_block::run(project, source, state, &name, kwargs);
            }
            "news" => return crate::component_block::run_complex(project, source, state, kwargs),
            other if bystrex_core::layout::own_component(other).is_some() => {
                return crate::own_component::run(project, source, state, other, kwargs);
            }
            other => {
                return Err(invalid(format!(
                    "block \"{other}\" does not exist; available: {}",
                    BLOCKS.join(", ")
                )))
            }
        };
        kwargs.assert_all_used()?;
        render_block(state, &name, Value::from(Serde(&data)))
    }
}

/// Bitrix parameters the block accepts and does not use: a migrated
/// `bitrix:menu` call with cache and menu depth opens without edits.
fn accept_bitrix_params(block: &str, kwargs: &Kwargs) -> Result<(), Error> {
    let keys: Vec<String> = kwargs.args().map(str::to_owned).collect();
    for key in keys {
        if core_blocks::ignored_param(block, &key) {
            let _: Value = kwargs.get(&key)?;
        }
    }
    Ok(())
}

pub(crate) fn render_block(state: &State, name: &str, ctx: Value) -> Result<Value, Error> {
    render_template(state, &bystrex_core::layout::component_template(name), ctx)
}

/// The block template `path` with page variables and block data `ctx`.
pub(crate) fn render_template(state: &State, path: &str, ctx: Value) -> Result<Value, Error> {
    let template = state.env().get_template(path)?;
    // The block sees page variables (request, site, edit mode), with its own data on top.
    let request = state.lookup("request").unwrap_or_default();
    let site = state.lookup("site").unwrap_or_default();
    let bx_edit = edit_area::enabled(state);
    let html = template.render(minijinja::context! { request, site, bx_edit, ..ctx })?;
    Ok(Value::from_safe_string(html))
}
