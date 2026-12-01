#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Plugin sandbox: handlers, time and memory limits, errors, the bus.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bystrex_core::config::ModulesConfig;
use bystrex_core::events::{EventBus, EventCtx};
use bystrex_js::{attach, load_source, Host, Limits, NoHost, Plugin, PluginError};
use serde_json::{json, Value};

struct Echo;

impl Host for Echo {
    fn call(&self, method: &str, args: Value) -> Result<Value, String> {
        match method {
            "iblock.get" => Ok(json!({"ID": args["id"], "NAME": "News item"})),
            _ => Err(format!("{method}: no such method")),
        }
    }
}

fn limits() -> Limits {
    Limits {
        sync: Duration::from_millis(50),
        after: Duration::from_millis(200),
        load: Duration::from_millis(300),
        memory: 16 * 1024 * 1024,
    }
}

fn load(source: &str) -> Result<Plugin, PluginError> {
    load_source(
        "test.js",
        source,
        &ModulesConfig::default(),
        Arc::new(Echo),
        limits(),
    )
}

#[tokio::test]
async fn handlers_change_data_and_cancel() {
    let plugin = load(
        r#"// @ts-check
        bystrex.on("before:element.save", (ctx) => {
          ctx.element.NAME = ctx.element.NAME.trim();
          if (!ctx.element.CODE) return ctx.cancel("Symbolic code is not filled in");
        });
        bystrex.on("before:page.render", async (ctx) => {
          const e = await bystrex.iblock.get(7);
          ctx.title = e.NAME + " #" + e.ID;
        });"#,
    )
    .unwrap();
    assert_eq!(plugin.events, ["before:element.save", "before:page.render"]);
    let out = plugin
        .dispatch(
            "before:element.save",
            EventCtx::new(json!({"element": {"NAME": "  Tea", "CODE": ""}})),
        )
        .await
        .unwrap();
    assert_eq!(out.data["element"]["NAME"], "Tea");
    assert_eq!(
        out.cancelled.as_deref(),
        Some("Symbolic code is not filled in")
    );
    let out = plugin
        .dispatch("before:page.render", EventCtx::new(json!({})))
        .await
        .unwrap();
    assert_eq!(out.data["title"], "News item #7");
}

#[tokio::test]
async fn infinite_loop_is_interrupted_and_plugin_survives() {
    let plugin = load(
        r#"let n = 0;
        bystrex.on("before:page.render", (ctx) => {
          n += 1;
          if (ctx.spin) for (;;) {}
          ctx.calls = n;
        });"#,
    )
    .unwrap();
    let started = Instant::now();
    let error = plugin
        .dispatch("before:page.render", EventCtx::new(json!({"spin": true})))
        .await
        .unwrap_err();
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    assert!(error.contains("aborted"), "{error}");
    // The next call works and the plugin state is kept.
    let out = plugin
        .dispatch("before:page.render", EventCtx::new(json!({})))
        .await
        .unwrap();
    assert_eq!(out.data["calls"], 2);
    // An async infinite loop is interrupted too.
    let plugin =
        load(r#"bystrex.on("after:element.save", async () => { await null; while (true) {} });"#)
            .unwrap();
    let error = plugin
        .dispatch("after:element.save", EventCtx::new(json!({})))
        .await
        .unwrap_err();
    assert!(error.contains("aborted"), "{error}");
}

#[test]
fn load_errors_name_file_and_line() {
    let started = Instant::now();
    let error = load("for (;;) {}").err().unwrap();
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(error.file, "test.js");

    let error = load("const a = 1;\nconst b = ;\n").err().unwrap();
    assert_eq!(error.line, Some(2), "{error}");
    let error = load("\n\nbystrex.on(\"before:element.sav\", () => {});")
        .err()
        .unwrap();
    assert_eq!(error.line, Some(3), "{error}");
    assert!(error.message.contains("before:element.sav"), "{error}");
    let error = load("bystrex.on(\"calc:price\", () => {});").err().unwrap();
    assert!(error.message.contains("module"), "{error}");
}

#[tokio::test]
async fn memory_limit_and_host_errors_do_not_kill_plugin() {
    let plugin = load(
        r#"bystrex.on("before:page.render", (ctx) => {
          if (ctx.hog) { const a = []; for (;;) a.push("x".repeat(1024)); }
          if (ctx.bad) bystrex.iblock.add({});
          ctx.ok = true;
        });"#,
    )
    .unwrap();
    let error = plugin
        .dispatch("before:page.render", EventCtx::new(json!({"hog": true})))
        .await
        .unwrap_err();
    assert!(!error.is_empty());
    let error = plugin
        .dispatch("before:page.render", EventCtx::new(json!({"bad": true})))
        .await
        .unwrap_err();
    assert!(error.contains("no such method"), "{error}");
    let out = plugin
        .dispatch("before:page.render", EventCtx::new(json!({})))
        .await
        .unwrap();
    assert_eq!(out.data["ok"], true);
}

#[tokio::test]
async fn plugins_subscribe_to_bus() {
    let bus = EventBus::new(ModulesConfig::default());
    let spin = load_source(
        "a_spin.js",
        r#"bystrex.on("before:page.render", (ctx) => { ctx.x = 2; for (;;) {} });"#,
        &ModulesConfig::default(),
        Arc::new(NoHost),
        limits(),
    )
    .unwrap();
    let good = load_source(
        "b_good.js",
        r#"bystrex.on("before:page.render", (ctx) => { ctx.y = ctx.x + 1; });"#,
        &ModulesConfig::default(),
        Arc::new(NoHost),
        limits(),
    )
    .unwrap();
    assert!(attach(&bus, &[Arc::new(spin), Arc::new(good)]).is_empty());
    let started = Instant::now();
    let out = bus
        .emit_sync("before:page.render", EventCtx::new(json!({"x": 1})))
        .await;
    assert!(started.elapsed() < Duration::from_secs(1));
    // An interrupted handler does not change data; the next one works.
    assert_eq!(out.data, json!({"x": 1, "y": 2}));
    // A reload removes the previous handlers.
    assert!(attach(&bus, &[]).is_empty());
    assert!(!bus.has_handlers("before:page.render"));
}
