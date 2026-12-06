//! Server state. In dev mode the project is reread when files change.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::SystemTime;

use bystrex_core::events::EventBus;
use bystrex_core::Project;
use bystrex_db::Db;
use bystrex_js::{Plugin, PluginError};

use crate::clean_html::HtmlTrust;
use crate::error::WebError;
use crate::plugins;
use crate::queue_worker;
use crate::site::{fingerprint, Site};
use crate::state_load::load_site;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Hot reload, detailed errors, the server starts even with errors in files.
    Dev,
    /// Production: the project is read once, an error in files means a refusal at startup.
    Serve,
}

type Fingerprint = (u64, Option<SystemTime>);

pub(crate) struct Inner {
    root: PathBuf,
    pub(crate) db: Db,
    mode: Mode,
    /// A server, not a tool: runs the queue and writes hints for the agent.
    server: bool,
    pub(crate) bus: EventBus,
    site: RwLock<(Arc<Site>, Fingerprint)>,
    reload: tokio::sync::Mutex<()>,
    /// A signal to the queue worker: an event has appeared.
    pub(crate) queue_notify: Arc<tokio::sync::Notify>,
    /// A signal to the mail sender: a mail event has appeared.
    pub(crate) mail_notify: Arc<tokio::sync::Notify>,
    plugin_errors: RwLock<Vec<PluginError>>,
    /// Loaded plugins and their events: file → event names.
    plugin_events: RwLock<Vec<(String, Vec<String>)>>,
    /// Third-party modules: id → plugin with admin pages.
    modules: RwLock<HashMap<String, Arc<Plugin>>>,
    /// Own components and `result_modifier.js`: template blocks see them through `DbSource`.
    scripts: crate::own_component::Scripts,
    pub(crate) metrics: crate::metrics::Metrics,
    pub(crate) security: crate::security::Guard,
    page_cache: crate::page_cache::PageCache,
}

#[derive(Clone)]
pub struct AppState(pub(crate) Arc<Inner>);

impl AppState {
    pub async fn new(root: &Path, db: Db, mode: Mode) -> Result<Self, WebError> {
        Self::build(root, db, mode, true).await
    }

    /// State for tools (MCP): dev mode without a queue worker;
    /// `after:*` events are run by the running server, not by the tool.
    pub async fn for_tools(root: &Path, db: Db) -> Result<Self, WebError> {
        Self::build(root, db, Mode::Dev, false).await
    }

    async fn build(root: &Path, db: Db, mode: Mode, server: bool) -> Result<Self, WebError> {
        let mark = fingerprint(root);
        let scripts = crate::own_component::Scripts::default();
        let site = load_site(root, &db, mode, server, &scripts, None).await?;
        let bus = EventBus::new(site.project.config.modules.clone());
        let page_cache = crate::page_cache::PageCache::new(&site.project.config.cache);
        let state = Self(Arc::new(Inner {
            root: root.to_path_buf(),
            db,
            mode,
            server,
            bus,
            site: RwLock::new((Arc::new(site), mark)),
            reload: tokio::sync::Mutex::new(()),
            queue_notify: Arc::new(tokio::sync::Notify::new()),
            mail_notify: Arc::new(tokio::sync::Notify::new()),
            plugin_errors: RwLock::new(Vec::new()),
            plugin_events: RwLock::new(Vec::new()),
            modules: RwLock::new(HashMap::new()),
            scripts,
            metrics: crate::metrics::Metrics::default(),
            security: crate::security::Guard::default(),
            page_cache,
        }));
        let errors = state.reload_plugins().await;
        if mode == Mode::Serve {
            if let Some(error) = errors.first() {
                return Err(WebError::Plugin(error.to_string()));
            }
        }
        if server {
            queue_worker::spawn(Arc::downgrade(&state.0));
            crate::mailer::spawn(Arc::downgrade(&state.0));
            crate::webhooks::spawn(Arc::downgrade(&state.0));
            crate::cdek_tracking::spawn(Arc::downgrade(&state.0));
        }
        Ok(state)
    }

    /// Rereads site code and modules and replaces their handlers on the bus.
    async fn reload_plugins(&self) -> Vec<PluginError> {
        let site = self.current().0;
        let (root, db) = (self.0.root.clone(), self.0.db.clone());
        let handle = tokio::runtime::Handle::current();
        let state = Arc::downgrade(&self.0);
        let loaded = tokio::task::spawn_blocking(move || {
            plugins::load(&root, &site.project, &db, handle, state)
        })
        .await;
        let plugins::Loaded {
            plugins,
            modules,
            components,
            modifiers,
            mut errors,
        } = loaded.unwrap_or_else(|error| plugins::Loaded {
            plugins: Vec::new(),
            modules: Vec::new(),
            components: Vec::new(),
            modifiers: Vec::new(),
            errors: vec![PluginError {
                file: String::new(),
                line: None,
                message: error.to_string(),
            }],
        });
        *self.0.modules.write().unwrap_or_else(|e| e.into_inner()) = modules.into_iter().collect();
        let scripts = &self.0.scripts;
        *scripts
            .components
            .write()
            .unwrap_or_else(|e| e.into_inner()) = components.into_iter().collect();
        *scripts.modifiers.write().unwrap_or_else(|e| e.into_inner()) =
            modifiers.into_iter().collect();
        let events = plugins
            .iter()
            .map(|p| (p.file.clone(), p.events.clone()))
            .collect();
        *self
            .0
            .plugin_events
            .write()
            .unwrap_or_else(|e| e.into_inner()) = events;
        errors.extend(bystrex_js::attach(&self.0.bus, &plugins));
        for error in &errors {
            tracing::error!("{error}");
        }
        *self
            .0
            .plugin_errors
            .write()
            .unwrap_or_else(|e| e.into_inner()) = errors.clone();
        errors
    }

    /// A module admin page: the `bystrex.admin.page` handler gets the request
    /// and returns list or form data.
    pub async fn module_page(
        &self,
        module: &str,
        page: &str,
        request: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let plugin = self
            .0
            .modules
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(module)
            .cloned()
            .ok_or_else(|| format!("module {module} is not loaded"))?;
        if !plugin.pages.iter().any(|p| p == page) {
            return Err(format!("module {module} has no page {page}"));
        }
        plugin.page(page, request).await
    }

    /// Admin pages of a loaded module.
    pub fn module_pages(&self, module: &str) -> Vec<String> {
        self.0
            .modules
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(module)
            .map(|p| p.pages.clone())
            .unwrap_or_default()
    }

    /// Plugin loading errors (in dev mode the server works with them too).
    pub fn plugin_errors(&self) -> Vec<PluginError> {
        self.0
            .plugin_errors
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Loaded plugins: the file and the events it subscribes to.
    pub fn plugin_events(&self) -> Vec<(String, Vec<String>)> {
        self.0
            .plugin_events
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Queues an asynchronous event; it runs after the response, with retries.
    pub async fn emit_after(&self, name: &str, data: &serde_json::Value) -> Result<(), WebError> {
        bystrex_db::queue::push(self.0.db.write(), name, data).await?;
        self.notify_queue();
        Ok(())
    }

    /// Wakes the queue worker, after the event is written in the action's transaction.
    pub fn notify_queue(&self) {
        self.0.queue_notify.notify_one();
    }

    /// Runs queue events that are due without waiting for the worker.
    pub async fn run_queue(&self) -> usize {
        queue_worker::run_due(&self.0).await
    }

    /// Sends webhooks that are due without waiting for the worker.
    pub async fn run_webhooks(&self) -> usize {
        let allow = self.site().await.project.config.webhooks.allow.clone();
        crate::webhooks::run_due(&self.0, &allow).await
    }

    /// Reads the СДЭК statuses of parcels due for a check, as the background
    /// worker does; returns how many parcels it asked about.
    pub async fn run_cdek_tracking(&self) -> usize {
        let config = self.site().await.project.config.delivery.clone();
        crate::cdek_tracking::run_due(&self.0, &config).await
    }

    /// Adds (`id = None`) or updates an element with Bitrix checks and events,
    /// like `bystrex.iblock.add/update`. `Ok(None)` means there is no element to update;
    /// `Err` is a Bitrix error text (messages with `<br>`).
    pub async fn save_element(
        &self,
        id: Option<i64>,
        fields: serde_json::Map<String, serde_json::Value>,
    ) -> Result<Option<i64>, String> {
        crate::element_api::save(&self.0, id, fields, HtmlTrust::Raw).await
    }

    /// The same, but text and property HTML from an untrusted author (an editor
    /// without administrator rights or an API key) is sanitized.
    pub async fn save_element_as(
        &self,
        id: Option<i64>,
        fields: serde_json::Map<String, serde_json::Value>,
        trust: HtmlTrust,
    ) -> Result<Option<i64>, String> {
        crate::element_api::save(&self.0, id, fields, trust).await
    }

    /// Deletes an element with the `before/after:element.delete` events.
    pub async fn delete_element(&self, id: i64) -> Result<(), String> {
        crate::element_api::delete(&self.0, id).await
    }

    pub fn root(&self) -> &Path {
        &self.0.root
    }
    pub fn metrics(&self) -> &crate::metrics::Metrics {
        &self.0.metrics
    }
    pub fn db(&self) -> &Db {
        &self.0.db
    }
    /// Cached pages of anonymous visitors (`[cache] pages`).
    pub fn page_cache(&self) -> &crate::page_cache::PageCache {
        &self.0.page_cache
    }

    pub fn mode(&self) -> Mode {
        self.0.mode
    }
    /// The event bus: Rust handlers and code from `local/php_interface/*.js` and modules.
    pub fn bus(&self) -> &EventBus {
        &self.0.bus
    }

    fn current(&self) -> (Arc<Site>, Fingerprint) {
        self.0
            .site
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The current site. In dev mode it first checks whether files have changed.
    pub async fn site(&self) -> Arc<Site> {
        let (site, mark) = self.current();
        if self.0.mode == Mode::Serve || fingerprint(&self.0.root) == mark {
            return site;
        }
        self.reload_if_changed().await
    }

    async fn reload_if_changed(&self) -> Arc<Site> {
        let _guard = self.0.reload.lock().await;
        let (site, loaded) = self.current();
        if loaded == fingerprint(&self.0.root) {
            return site;
        }
        self.load_fresh(site, self.0.mode).await
    }

    /// Rereads the project and modules now, in any mode: after the admin
    /// enabled or disabled a module. On error the previous version stays.
    pub async fn reload(&self) -> Result<Arc<Site>, WebError> {
        let _guard = self.0.reload.lock().await;
        let (site, _) = self.current();
        let fresh = load_site(
            &self.0.root,
            &self.0.db,
            self.0.mode,
            self.0.server,
            &self.0.scripts,
            Some(&site),
        )
        .await?;
        Ok(self.install(Arc::new(fresh)).await)
    }

    async fn load_fresh(&self, site: Arc<Site>, mode: Mode) -> Arc<Site> {
        match load_site(
            &self.0.root,
            &self.0.db,
            mode,
            self.0.server,
            &self.0.scripts,
            Some(&site),
        )
        .await
        {
            Ok(fresh) => self.install(Arc::new(fresh)).await,
            Err(error) => {
                tracing::error!(%error, "could not reload the project, the previous version keeps running");
                site
            }
        }
    }

    async fn install(&self, fresh: Arc<Site>) -> Arc<Site> {
        let mark = fingerprint(&self.0.root);
        {
            let mut slot = self.0.site.write().unwrap_or_else(|e| e.into_inner());
            *slot = (fresh.clone(), mark);
        }
        crate::file_stamps::clear();
        self.0.page_cache.site_reloaded();
        self.0.bus.set_modules(fresh.project.config.modules.clone());
        self.reload_plugins().await;
        // Again: pages rendered while the plugins were loading are dropped too.
        self.0.page_cache.site_reloaded();
        tracing::info!("project reloaded");
        fresh
    }
}

impl Inner {
    /// `#SITE_DIR#` of the current site, for addresses of written elements.
    pub(crate) fn site_dirs(&self) -> bystrex_core::sites::SiteDirs {
        self.loaded().project.config.site_dirs()
    }

    /// The current site structure.
    pub(crate) fn project(&self) -> Arc<Project> {
        self.loaded().project.clone()
    }

    /// The site loaded now, without checking for file changes.
    pub(crate) fn loaded(&self) -> Arc<Site> {
        self.site
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .0
            .clone()
    }
}
