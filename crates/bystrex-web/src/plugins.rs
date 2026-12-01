//! Site code (`local/php_interface/*.js`) and modules (`local/modules/<id>/`):
//! loading and the `bystrex.*` host functions.

use std::path::Path;
use std::sync::{Arc, Weak};

use bystrex_core::layout::PHP_INTERFACE;
use bystrex_core::package::options;
use bystrex_core::Project;
use bystrex_db::getlist::{self, ListParams};
use bystrex_db::{elements, iblocks, Db};
use bystrex_js::{Host, Limits, Plugin, PluginError};
use serde::Deserialize;

use crate::element_api;
use crate::module_host::ModuleHost;
use crate::state::Inner;
use serde_json::{json, Value};

/// `bystrex.iblock.list` arguments: selection parameters and the infoblock code.
#[derive(Deserialize)]
struct ListArgs {
    #[serde(default)]
    iblock: Option<String>,
    #[serde(flatten)]
    params: ListParams,
}

#[derive(Clone, Copy, PartialEq)]
enum ListMode {
    Rows,
    Count,
    Page,
}

/// Plugin host functions: site data through repositories, no raw SQL.
pub(crate) struct SiteHost {
    pub(crate) db: Db,
    pub(crate) handle: tokio::runtime::Handle,
    /// Site state for writes with events; a weak reference, since the bus holds the plugins.
    state: Weak<Inner>,
}

/// An ID from an argument: a number or a string with a number.
fn id_arg(method: &str, args: &Value) -> Result<i64, String> {
    args["id"]
        .as_i64()
        .or_else(|| args["id"].as_str().and_then(|s| s.trim().parse().ok()))
        .ok_or_else(|| format!("bystrex.{method}: a numeric id is required"))
}

impl SiteHost {
    fn element_get(&self, args: &Value) -> Result<Value, String> {
        let id = id_arg("iblock.get", args)?;
        let row = self
            .handle
            .block_on(elements::by_id(&self.db, id))
            .map_err(|e| e.to_string())?;
        Ok(row.map_or(Value::Null, |e| {
            json!({
                "ID": e.id,
                "IBLOCK_ID": e.iblock_id,
                "IBLOCK_SECTION_ID": e.section_id,
                "NAME": e.name,
                "CODE": e.code,
                "XML_ID": e.xml_id,
                "ACTIVE": if e.active { "Y" } else { "N" },
                "SORT": e.sort,
                "ACTIVE_FROM": e.active_from,
                "ACTIVE_TO": e.active_to,
                "PREVIEW_TEXT": e.preview_text,
                "DETAIL_TEXT": e.detail_text,
                "DETAIL_PAGE_URL": e.url,
                "PROPERTIES": e.props_map(),
            })
        }))
    }

    fn inner(&self, method: &str) -> Result<Arc<Inner>, String> {
        self.state
            .upgrade()
            .ok_or_else(|| format!("bystrex.{method}: the site is stopped"))
    }

    /// Add and update: the new element's ID, `true`/`false` for an update.
    fn element_save(&self, method: &str, args: Value) -> Result<Value, String> {
        let inner = self.inner(method)?;
        let (id, fields) = match method {
            "iblock.add" => (None, args),
            _ => (Some(id_arg(method, &args)?), args["fields"].clone()),
        };
        let Value::Object(fields) = fields else {
            return Err(format!("bystrex.{method}: fields must be an object"));
        };
        let saved = self.handle.block_on(element_api::save(
            &inner,
            id,
            fields,
            // Site and module code writes HTML as an administrator.
            crate::clean_html::HtmlTrust::Raw,
        ))?;
        Ok(match (id, saved) {
            (None, Some(new)) => json!(new),
            (_, saved) => json!(saved.is_some()),
        })
    }

    fn element_delete(&self, method: &str, args: &Value) -> Result<Value, String> {
        let inner = self.inner(method)?;
        let id = id_arg(method, args)?;
        self.handle.block_on(element_api::delete(&inner, id))?;
        Ok(json!(true))
    }

    /// A mail event into the queue; the sender is woken at once.
    fn mail_send(&self, method: &str, args: &Value) -> Result<Value, String> {
        let inner = self.inner(method)?;
        let event = args["event"].as_str().unwrap_or_default();
        let fields = match &args["fields"] {
            Value::Object(map) => map.clone(),
            Value::Null => serde_json::Map::new(),
            _ => return Err(format!("bystrex.{method}: event fields must be an object")),
        };
        let id = self
            .handle
            .block_on(bystrex_db::mail::send(inner.db.write(), event, &fields))
            .map_err(|e| format!("bystrex.{method}: {e}"))?;
        inner.mail_notify.notify_one();
        Ok(json!(id))
    }

    /// A `GetList`-style selection: rows, the record count or a page with navigation.
    fn element_list(&self, method: &str, args: Value, mode: ListMode) -> Result<Value, String> {
        let ListArgs { iblock, mut params } =
            serde_json::from_value(args).map_err(|e| format!("bystrex.{method}: {e}"))?;
        if let Some(code) = iblock {
            let row = self
                .handle
                .block_on(iblocks::by_code(&self.db, &code))
                .map_err(|e| e.to_string())?
                .ok_or_else(|| format!("bystrex.{method}: infoblock \"{code}\" not found"))?;
            params.filter.insert("IBLOCK_ID".into(), json!(row.id));
        }
        if mode == ListMode::Count {
            params.group = Some(Vec::new());
        }
        let result = self
            .handle
            .block_on(getlist::list(&self.db, &params))
            .map_err(|e| format!("bystrex.{method}: {e}"))?;
        Ok(match (mode, result.count) {
            (_, Some(count)) => json!(count),
            (ListMode::Page, None) => json!({ "rows": result.rows, "nav": result.nav }),
            _ => json!(result.rows),
        })
    }
}

impl SiteHost {
    fn project(&self, method: &str) -> Result<Arc<Project>, String> {
        Ok(self.inner(method)?.project())
    }

    /// Module settings: site code reads any module by giving its id.
    fn settings(&self, method: &str, args: &Value) -> Result<Value, String> {
        let id = args["module"]
            .as_str()
            .ok_or_else(|| format!("bystrex.{method}: specify the module id"))?;
        let project = self.project(method)?;
        let package = project
            .packages
            .iter()
            .find(|p| p.id() == id)
            .ok_or_else(|| format!("bystrex.{method}: no module {id}"))?;
        let values = options::read(&project.root, package);
        Ok(match method {
            "settings.all" => json!(values),
            _ => {
                let code = args["code"].as_str().unwrap_or_default();
                values.get(code).map_or(Value::Null, |v| json!(v))
            }
        })
    }

    /// Currencies: only with the "Catalog" module enabled.
    fn currency(&self, method: &str, args: &Value) -> Result<Value, String> {
        if !self.project(method)?.config.modules.catalog {
            return Err(format!("bystrex.{method}: the \"Catalog\" module is off"));
        }
        self.handle
            .block_on(crate::currency_api::call(&self.db, method, args))
    }

    /// `CModule::IncludeModule`: a core or third-party module is enabled.
    fn module_included(&self, args: &Value) -> Result<Value, String> {
        let id = args["id"].as_str().unwrap_or_default();
        let project = self.project("module.included")?;
        let modules = &project.config.modules;
        Ok(json!(match id {
            "main" | "iblock" | "search" | "fileman" => true,
            "catalog" => modules.catalog,
            "sale" => modules.shop,
            _ => project.packages.iter().any(|p| p.id() == id && p.enabled),
        }))
    }
}

impl Host for SiteHost {
    fn call(&self, method: &str, args: Value) -> Result<Value, String> {
        match method {
            "iblock.get" => self.element_get(&args),
            "iblock.list" => self.element_list(method, args, ListMode::Rows),
            "iblock.count" => self.element_list(method, args, ListMode::Count),
            "iblock.page" => self.element_list(method, args, ListMode::Page),
            "iblock.add" | "iblock.update" => self.element_save(method, args),
            "iblock.delete" => self.element_delete(method, &args),
            "settings.get" | "settings.all" => self.settings(method, &args),
            "module.included" => self.module_included(&args),
            "mail.send" => self.mail_send(method, &args),
            m if m.starts_with("currency.") => self.currency(method, &args),
            _ => Err(format!("bystrex.{method}: the method is not supported yet")),
        }
    }
}

/// Loaded site and module code.
pub(crate) struct Loaded {
    pub plugins: Vec<Arc<Plugin>>,
    /// Third-party modules: id → plugin (for admin pages).
    pub modules: Vec<(String, Arc<Plugin>)>,
    /// Own components: `ns:name` → plugin with `bystrex.component`.
    pub components: Vec<(String, Arc<Plugin>)>,
    /// `result_modifier.js` handlers: template folder → plugin.
    pub modifiers: Vec<(String, Arc<Plugin>)>,
    pub errors: Vec<PluginError>,
}

/// Loads site code and enabled modules. Blocks the thread until the files run.
pub(crate) fn load(
    root: &Path,
    project: &Project,
    db: &Db,
    handle: tokio::runtime::Handle,
    state: Weak<Inner>,
) -> Loaded {
    let host = Arc::new(SiteHost {
        db: db.clone(),
        handle,
        state,
    });
    let modules_cfg = &project.config.modules;
    let (site, mut errors) = bystrex_js::load_dir(
        root,
        PHP_INTERFACE,
        modules_cfg,
        host.clone(),
        Limits::default(),
    );
    let mut plugins: Vec<Arc<Plugin>> = site.into_iter().map(Arc::new).collect();
    let (own, own_errors) =
        bystrex_js::load_components(root, modules_cfg, host.clone(), Limits::default());
    errors.extend(own_errors);
    let mut components = Vec::new();
    for (name, plugin) in own {
        let plugin = Arc::new(plugin);
        // A component may also subscribe to events, like site code.
        plugins.push(plugin.clone());
        components.push((name, plugin));
    }
    let (found, modifier_errors) =
        bystrex_js::load_modifiers(root, modules_cfg, host.clone(), Limits::default());
    errors.extend(modifier_errors);
    let modifiers = found
        .into_iter()
        .map(|(folder, plugin)| (folder, Arc::new(plugin)))
        .collect();
    let mut modules = Vec::new();
    for package in project.packages.iter().filter(|p| p.enabled) {
        let mut sources = Vec::new();
        for file in package.sources() {
            match std::fs::read_to_string(package.dir.join(&file)) {
                Ok(text) => sources.push((package.rel(&file), text)),
                Err(e) => errors.push(PluginError {
                    file: package.rel(&file),
                    line: None,
                    message: e.to_string(),
                }),
            }
        }
        let mut limits = Limits::default();
        if let Some(mb) = package.manifest.permissions.memory_mb {
            limits.memory = usize::try_from(mb).unwrap_or(64).clamp(4, 512) * 1024 * 1024;
        }
        let module_host = Arc::new(ModuleHost::new(host.clone(), root, package.clone()));
        let name = package.rel("");
        let name = name.trim_end_matches('/');
        match bystrex_js::load_sources(
            name,
            sources,
            modules_cfg,
            module_host,
            limits,
            Some(package.id()),
        ) {
            Ok(plugin) => {
                let plugin = Arc::new(plugin);
                modules.push((package.id().to_owned(), plugin.clone()));
                plugins.push(plugin);
            }
            Err(error) => errors.push(error),
        }
    }
    Loaded {
        plugins,
        modules,
        components,
        modifiers,
        errors,
    }
}
