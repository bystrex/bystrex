//! Event bus: Rust subscribers and JavaScript plugins (`bystrex-js`).
//!
//! Two loops: the synchronous one (`before:*`, `calc:*`) runs before the action,
//! may change the data or cancel the operation, and is limited by a timeout;
//! the asynchronous one (`after:*`) runs after the response. The server queues asynchronous
//! events in SQLite and runs them through `run_after` with retries.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde_json::Value;

use crate::config::ModulesConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Module {
    Catalog,
    Shop,
}

/// A v1 event and the public 1C-Bitrix events it corresponds to.
#[derive(Debug, Clone, Copy)]
pub struct EventDef {
    pub name: &'static str,
    pub bitrix: &'static [&'static str],
    pub module: Option<Module>,
}

const fn def(
    name: &'static str,
    bitrix: &'static [&'static str],
    module: Option<Module>,
) -> EventDef {
    EventDef {
        name,
        bitrix,
        module,
    }
}

pub const EVENTS: &[EventDef] = &[
    def(
        "before:element.save",
        &["OnBeforeIBlockElementAdd", "OnBeforeIBlockElementUpdate"],
        None,
    ),
    def(
        "after:element.save",
        &["OnAfterIBlockElementAdd", "OnAfterIBlockElementUpdate"],
        None,
    ),
    def(
        "before:element.delete",
        &["OnBeforeIBlockElementDelete"],
        None,
    ),
    def(
        "after:element.delete",
        &["OnAfterIBlockElementDelete"],
        None,
    ),
    def("after:form.result.add", &["onAfterResultAdd"], None),
    def("calc:price", &["OnGetOptimalPrice"], Some(Module::Catalog)),
    def("calc:delivery", &[], Some(Module::Shop)),
    def(
        "before:basket.add",
        &["OnBeforeBasketAdd"],
        Some(Module::Shop),
    ),
    def(
        "before:order.create",
        &["OnSaleOrderBeforeSaved"],
        Some(Module::Shop),
    ),
    def(
        "after:order.create",
        &["OnSaleOrderSaved"],
        Some(Module::Shop),
    ),
    def("after:order.paid", &["OnSaleOrderPaid"], Some(Module::Shop)),
    def(
        "after:order.status",
        &["OnSaleStatusOrderChange"],
        Some(Module::Shop),
    ),
    def("before:user.register", &["OnBeforeUserRegister"], None),
    def("before:form.submit", &["onBeforeResultAdd"], None),
    def("after:form.submit", &["onAfterResultAdd"], None),
    def("before:page.render", &["OnBeforeProlog", "OnEpilog"], None),
    def(
        "before:1c.import",
        &["OnBeforeCatalogImport1C"],
        Some(Module::Catalog),
    ),
    def(
        "after:1c.import",
        &["OnSuccessCatalogImport1C"],
        Some(Module::Catalog),
    ),
    def(
        "after:1c.complete",
        &["OnCompleteCatalogImport1C"],
        Some(Module::Catalog),
    ),
    def("after:stock.change", &[], Some(Module::Catalog)),
];

pub fn event_def(name: &str) -> Option<&'static EventDef> {
    EVENTS.iter().find(|e| e.name == name)
}

/// Whether the event is in the synchronous loop.
pub fn is_sync(name: &str) -> bool {
    name.starts_with("before:") || name.starts_with("calc:")
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EventError {
    #[error("event \"{0}\" does not exist")]
    Unknown(String),
    #[error("event \"{0}\" is available only when its module is enabled")]
    ModuleDisabled(String),
}

/// Event context: data the handler may change.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EventCtx {
    pub data: Value,
    pub cancelled: Option<String>,
    pub redirect: Option<String>,
}

impl EventCtx {
    pub fn new(data: Value) -> Self {
        Self {
            data,
            ..Self::default()
        }
    }

    /// Cancels the operation with a message for the user.
    pub fn cancel(&mut self, reason: impl Into<String>) {
        self.cancelled = Some(reason.into());
    }
}

pub type HandlerFuture = Pin<Box<dyn Future<Output = Result<EventCtx, String>> + Send>>;
type Handler = Arc<dyn Fn(EventCtx) -> HandlerFuture + Send + Sync>;

pub const DEFAULT_SYNC_TIMEOUT: Duration = Duration::from_millis(50);

/// A handler and the group it belongs to (`None` means no group).
type Entry = (Option<Arc<str>>, Handler);

pub struct EventBus {
    handlers: RwLock<HashMap<&'static str, Vec<Entry>>>,
    modules: RwLock<ModulesConfig>,
    sync_timeout: Duration,
}

impl EventBus {
    pub fn new(modules: ModulesConfig) -> Self {
        Self {
            handlers: RwLock::new(HashMap::new()),
            modules: RwLock::new(modules),
            sync_timeout: DEFAULT_SYNC_TIMEOUT,
        }
    }

    pub fn with_sync_timeout(mut self, timeout: Duration) -> Self {
        self.sync_timeout = timeout;
        self
    }

    /// Modules after rereading the settings: events of an enabled module
    /// become available, handlers of a disabled module's events are removed.
    pub fn set_modules(&self, modules: ModulesConfig) {
        *self.modules.write().unwrap_or_else(|e| e.into_inner()) = modules;
        let mut map = self.handlers.write().unwrap_or_else(|e| e.into_inner());
        map.retain(|name, _| event_def(name).is_some_and(|def| self.module_enabled(def)));
    }

    fn module_enabled(&self, def: &EventDef) -> bool {
        let modules = self.modules.read().unwrap_or_else(|e| e.into_inner());
        match def.module {
            None => true,
            Some(Module::Catalog) => modules.catalog,
            Some(Module::Shop) => modules.shop,
        }
    }

    /// Subscribes a handler. The name is checked against the v1 event table.
    pub fn on<F, Fut>(&self, name: &str, handler: F) -> Result<(), EventError>
    where
        F: Fn(EventCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<EventCtx, String>> + Send + 'static,
    {
        self.subscribe(None, name, handler)
    }

    /// Subscribes a handler in a group: the group can be removed as a whole (`clear_group`).
    pub fn on_in<F, Fut>(&self, group: &str, name: &str, handler: F) -> Result<(), EventError>
    where
        F: Fn(EventCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<EventCtx, String>> + Send + 'static,
    {
        self.subscribe(Some(Arc::from(group)), name, handler)
    }

    /// Removes all handlers of a group.
    pub fn clear_group(&self, group: &str) {
        let mut map = self.handlers.write().unwrap_or_else(|e| e.into_inner());
        for list in map.values_mut() {
            list.retain(|(g, _)| g.as_deref() != Some(group));
        }
    }

    /// Whether the event has subscribers.
    pub fn has_handlers(&self, name: &str) -> bool {
        let map = self.handlers.read().unwrap_or_else(|e| e.into_inner());
        map.get(name).is_some_and(|list| !list.is_empty())
    }

    fn subscribe<F, Fut>(
        &self,
        group: Option<Arc<str>>,
        name: &str,
        handler: F,
    ) -> Result<(), EventError>
    where
        F: Fn(EventCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<EventCtx, String>> + Send + 'static,
    {
        let def = event_def(name).ok_or_else(|| EventError::Unknown(name.to_owned()))?;
        if !self.module_enabled(def) {
            return Err(EventError::ModuleDisabled(name.to_owned()));
        }
        let boxed: Handler = Arc::new(move |ctx| Box::pin(handler(ctx)));
        let mut map = self.handlers.write().unwrap_or_else(|e| e.into_inner());
        map.entry(def.name).or_default().push((group, boxed));
        Ok(())
    }

    fn handlers_for(&self, name: &str) -> Vec<Handler> {
        let map = self.handlers.read().unwrap_or_else(|e| e.into_inner());
        map.get(name)
            .map(|list| list.iter().map(|(_, h)| h.clone()).collect())
            .unwrap_or_default()
    }

    /// The synchronous loop. A handler failure or timeout does not abort the action:
    /// it continues with the data as it was before that handler.
    pub async fn emit_sync(&self, name: &str, mut ctx: EventCtx) -> EventCtx {
        for handler in self.handlers_for(name) {
            match tokio::time::timeout(self.sync_timeout, handler(ctx.clone())).await {
                Ok(Ok(next)) => ctx = next,
                Ok(Err(error)) => tracing::error!(event = name, %error, "event handler"),
                Err(_) => tracing::error!(
                    event = name,
                    timeout_ms = self.sync_timeout.as_millis() as u64,
                    "the event handler exceeded the timeout and was aborted"
                ),
            }
            if ctx.cancelled.is_some() || ctx.redirect.is_some() {
                break;
            }
        }
        ctx
    }

    /// Runs the handlers of an asynchronous event from the queue one by one.
    /// An error in any of them means the whole event is retried ("at least once").
    pub async fn run_after(&self, name: &str, data: Value) -> Result<(), String> {
        let mut errors = Vec::new();
        for handler in self.handlers_for(name) {
            if let Err(error) = handler(EventCtx::new(data.clone())).await {
                errors.push(error);
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }

    /// The asynchronous loop without a queue: handlers run in the background.
    pub fn emit_after(&self, name: &str, data: Value) -> Vec<tokio::task::JoinHandle<()>> {
        let event = name.to_owned();
        self.handlers_for(name)
            .into_iter()
            .map(|handler| {
                let ctx = EventCtx::new(data.clone());
                let event = event.clone();
                tokio::spawn(async move {
                    if let Err(error) = handler(ctx).await {
                        tracing::error!(event = %event, %error, "event handler");
                    }
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
