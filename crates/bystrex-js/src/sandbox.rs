//! Plugin thread: the QuickJS runtime, file loading and handler calls.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use bystrex_core::config::ModulesConfig;
use bystrex_core::events::{is_sync, EventCtx};
use rquickjs::context::EvalOptions;
use rquickjs::{CatchResultExt, Context, Ctx, Function, Runtime};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::oneshot;

use crate::deadline::{deadline_passed, drain, Deadline, NO_DEADLINE};
use crate::errors::caught;
use crate::loader::{allowed_events, bitrix_events};
use crate::{Host, Limits, PluginError};

const PRELUDE: &str = include_str!("prelude.js");
/// Bitrix-style API on top of `bystrex.*`.
const COMPAT: &str = include_str!("compat.js");
/// JavaScript stack limit, in bytes.
const JS_STACK: usize = 1024 * 1024;
/// Plugin thread stack, in bytes.
const THREAD_STACK: usize = 4 * 1024 * 1024;

static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

thread_local! {
    /// Plugin whose thread is running (0 means not a plugin thread).
    static CURRENT: Cell<usize> = const { Cell::new(0) };
}

/// A loaded plugin. The plugin thread lives as long as this object.
pub struct Plugin {
    /// Plugin file or module directory, relative to the project root.
    pub file: String,
    /// Events the plugin subscribed to.
    pub events: Vec<String>,
    /// Admin pages (`bystrex.admin.page`).
    pub pages: Vec<String>,
    /// The file declared a site component (`bystrex.component`).
    pub component: bool,
    id: usize,
    limits: Limits,
    jobs: mpsc::Sender<Job>,
}

/// What to call in the plugin thread.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Event,
    Page,
    Component,
}

/// Plugin subscriptions after the file is loaded.
struct Loaded {
    events: Vec<String>,
    pages: Vec<String>,
    component: bool,
}

struct Job {
    kind: Kind,
    event: String,
    data: String,
    budget: Duration,
    reply: oneshot::Sender<Result<Outcome, String>>,
}

#[derive(Deserialize)]
struct Outcome {
    ok: bool,
    #[serde(default)]
    data: Value,
    #[serde(default)]
    cancelled: Option<String>,
    #[serde(default)]
    redirect: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

impl Plugin {
    /// Calls the plugin handlers for an event. An error is a message for the log;
    /// on error the event data stays unchanged.
    pub async fn dispatch(&self, event: &str, mut ctx: EventCtx) -> Result<EventCtx, String> {
        if CURRENT.with(Cell::get) == self.id {
            // A plugin host function raised the event: it cannot be delivered to the
            // plugin itself, because its thread is waiting for the host reply.
            return Err(format!(
                "{}: event {event} from its own call skipped",
                self.file
            ));
        }
        let budget = if is_sync(event) {
            self.limits.sync
        } else {
            self.limits.after
        };
        let data = serde_json::to_string(&ctx.data).map_err(|e| e.to_string())?;
        let (reply, answer) = oneshot::channel();
        let stopped = || format!("{}: plugin stopped", self.file);
        self.jobs
            .send(Job {
                kind: Kind::Event,
                event: event.to_owned(),
                data,
                budget,
                reply,
            })
            .map_err(|_| stopped())?;
        let outcome = answer.await.map_err(|_| stopped())??;
        if !outcome.ok {
            return Err(format!(
                "{}: {}",
                self.file,
                outcome.error.unwrap_or_default()
            ));
        }
        ctx.data = outcome.data;
        ctx.cancelled = ctx.cancelled.or(outcome.cancelled);
        ctx.redirect = ctx.redirect.or(outcome.redirect);
        Ok(ctx)
    }

    /// Package admin page: request → reply of the `bystrex.admin.page` handler.
    pub async fn page(&self, name: &str, request: &Value) -> Result<Value, String> {
        self.call(Kind::Page, name, request, self.limits.after)
            .await
    }

    /// Site component: `arParams` → `arResult`. Called while rendering a page,
    /// so it gets the same time limit as synchronous handlers.
    pub async fn component(&self, params: &Value) -> Result<Value, String> {
        if !self.component {
            return Err(format!("{}: the component is not declared", self.file));
        }
        self.call(Kind::Component, "component", params, self.limits.sync)
            .await
    }

    async fn call(
        &self,
        kind: Kind,
        name: &str,
        data: &Value,
        budget: Duration,
    ) -> Result<Value, String> {
        let (reply, answer) = oneshot::channel();
        let stopped = || format!("{}: plugin stopped", self.file);
        self.jobs
            .send(Job {
                kind,
                event: name.to_owned(),
                data: data.to_string(),
                budget,
                reply,
            })
            .map_err(|_| stopped())?;
        let outcome = answer.await.map_err(|_| stopped())??;
        if !outcome.ok {
            return Err(format!(
                "{}: {}",
                self.file,
                outcome.error.unwrap_or_default()
            ));
        }
        Ok(outcome.data)
    }
}

/// Loads a plugin from source; returns once the file has run.
pub fn load_source(
    file: &str,
    source: &str,
    modules: &ModulesConfig,
    host: Arc<dyn Host>,
    limits: Limits,
) -> Result<Plugin, PluginError> {
    let sources = vec![(file.to_owned(), source.to_owned())];
    load_sources(file, sources, modules, host, limits, None)
}

/// Loads a module from several files run in order in one context.
/// `module` is the third-party module id: its settings are read without naming the id.
pub fn load_sources(
    name: &str,
    sources: Vec<(String, String)>,
    modules: &ModulesConfig,
    host: Arc<dyn Host>,
    limits: Limits,
    module: Option<&str>,
) -> Result<Plugin, PluginError> {
    let file = name;
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let (ready_tx, ready_rx) = mpsc::channel();
    let (jobs, jobs_rx) = mpsc::channel::<Job>();
    let worker = Worker {
        id,
        file: file.to_owned(),
        sources,
        allowed: allowed_events(modules),
        module: module.map(str::to_owned),
        host,
        limits,
    };
    let fail = |message: String| PluginError {
        file: file.to_owned(),
        line: None,
        message,
    };
    std::thread::Builder::new()
        .name(format!("plugin {file}"))
        .stack_size(THREAD_STACK)
        .spawn(move || worker.run(&ready_tx, &jobs_rx))
        .map_err(|e| fail(e.to_string()))?;
    let loaded = ready_rx
        .recv()
        .map_err(|_| fail("the plugin thread ended while loading".to_owned()))??;
    Ok(Plugin {
        file: file.to_owned(),
        events: loaded.events,
        pages: loaded.pages,
        component: loaded.component,
        id,
        limits,
        jobs,
    })
}

struct Worker {
    id: usize,
    file: String,
    sources: Vec<(String, String)>,
    allowed: String,
    module: Option<String>,
    host: Arc<dyn Host>,
    limits: Limits,
}

impl Worker {
    fn run(self, ready: &mpsc::Sender<Result<Loaded, PluginError>>, jobs: &mpsc::Receiver<Job>) {
        CURRENT.with(|c| c.set(self.id));
        let deadline = Deadline {
            start: Instant::now(),
            at: Arc::new(AtomicU64::new(NO_DEADLINE)),
        };
        let setup = || -> Result<(Runtime, Context), PluginError> {
            let rt = Runtime::new().map_err(|e| self.error(e.to_string()))?;
            rt.set_memory_limit(self.limits.memory);
            rt.set_max_stack_size(JS_STACK);
            let (start, at) = (deadline.start, deadline.at.clone());
            rt.set_interrupt_handler(Some(Box::new(move || {
                u64::try_from(start.elapsed().as_micros()).unwrap_or(NO_DEADLINE)
                    > at.load(Ordering::Relaxed)
            })));
            let context = Context::full(&rt).map_err(|e| self.error(e.to_string()))?;
            Ok((rt, context))
        };
        let (rt, context) = match setup() {
            Ok(pair) => pair,
            Err(error) => {
                let _ = ready.send(Err(error));
                return;
            }
        };
        deadline.set(self.limits.load);
        let loaded = context.with(|ctx| self.load(&ctx));
        let loaded = loaded.and_then(|loaded| {
            drain(&rt, &deadline).map_err(|m| self.error(m))?;
            Ok(loaded)
        });
        deadline.clear();
        let failed = loaded.is_err();
        if ready.send(loaded).is_err() || failed {
            return;
        }
        while let Ok(job) = jobs.recv() {
            deadline.set(job.budget);
            let result = context
                .with(|ctx| start_dispatch(&ctx, &job))
                .and_then(|()| drain(&rt, &deadline))
                .and_then(|()| context.with(|ctx| take_outcome(&ctx)));
            let result = result.map_err(|message| {
                if deadline_passed(&deadline) {
                    format!(
                        "handler {} aborted: longer than {} ms",
                        job.event,
                        job.budget.as_millis()
                    )
                } else {
                    message
                }
            });
            if result.is_err() {
                // Leftovers of an interrupted call must not run without a deadline.
                deadline.expire();
                let _ = drain(&rt, &deadline);
            }
            deadline.clear();
            let _ = job.reply.send(result);
        }
    }

    fn error(&self, message: String) -> PluginError {
        PluginError {
            file: self.file.clone(),
            line: None,
            message,
        }
    }

    /// Host functions, environment and the plugin file; returns subscriptions.
    fn load(&self, ctx: &Ctx<'_>) -> Result<Loaded, PluginError> {
        let globals = ctx.globals();
        let host = self.host.clone();
        let file = self.file.clone();
        let set = || -> rquickjs::Result<()> {
            globals.set(
                "__bx_host",
                Function::new(
                    ctx.clone(),
                    move |ctx: Ctx<'_>, method: String, args: String| -> rquickjs::Result<String> {
                        let args: Value = serde_json::from_str(&args).unwrap_or(Value::Null);
                        match host.call(&method, args) {
                            Ok(value) => Ok(value.to_string()),
                            Err(message) => Err(rquickjs::Exception::throw_message(&ctx, &message)),
                        }
                    },
                )?,
            )?;
            globals.set(
                "__bx_log",
                Function::new(
                    ctx.clone(),
                    move |level: String, message: String| match level.as_str() {
                        "error" => tracing::error!(plugin = %file, "{message}"),
                        "warn" => tracing::warn!(plugin = %file, "{message}"),
                        _ => tracing::info!(plugin = %file, "{message}"),
                    },
                )?,
            )?;
            globals.set("__bx_events", self.allowed.as_str())?;
            globals.set("__bx_bitrix", bitrix_events())?;
            globals.set("__bx_module", self.module.clone())?;
            Ok(())
        };
        set().map_err(|e| self.error(e.to_string()))?;
        for (file, source) in [("prelude.js", PRELUDE), ("compat.js", COMPAT)] {
            let mut options = EvalOptions::default();
            options.filename = Some(file.to_owned());
            ctx.eval_with_options::<(), _>(source, options)
                .catch(ctx)
                .map_err(|e| self.error(format!("plugin environment: {e}")))?;
        }
        for (file, source) in &self.sources {
            let mut options = EvalOptions::default();
            options.filename = Some(file.clone());
            options.strict = false;
            ctx.eval_with_options::<(), _>(source.as_str(), options)
                .catch(ctx)
                .map_err(|e| caught(&e, file))?;
        }
        let list = |getter: &str| -> Result<Vec<String>, PluginError> {
            let json: String = ctx.eval(getter).map_err(|e| self.error(e.to_string()))?;
            serde_json::from_str(&json).map_err(|e| self.error(e.to_string()))
        };
        let component: bool = ctx
            .eval("__bx_component_of()")
            .map_err(|e| self.error(e.to_string()))?;
        Ok(Loaded {
            events: list("__bx_events_of()")?,
            pages: list("__bx_pages_of()")?,
            component,
        })
    }
}

fn start_dispatch(ctx: &Ctx<'_>, job: &Job) -> Result<(), String> {
    let entry = match job.kind {
        Kind::Event => "__bx_dispatch",
        Kind::Page => "__bx_page",
        Kind::Component => "__bx_component",
    };
    let dispatch: Function = ctx.globals().get(entry).map_err(|e| e.to_string())?;
    dispatch
        .call::<_, ()>((job.event.as_str(), job.data.as_str()))
        .catch(ctx)
        .map_err(|e| e.to_string())
}

fn take_outcome(ctx: &Ctx<'_>) -> Result<Outcome, String> {
    let done: Option<String> = ctx.globals().get("__bx_done").map_err(|e| e.to_string())?;
    let done =
        done.ok_or_else(|| "the handler did not finish: the promise is not settled".to_owned())?;
    serde_json::from_str(&done).map_err(|e| e.to_string())
}
