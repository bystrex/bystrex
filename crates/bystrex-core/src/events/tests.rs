//! Event bus: handlers, modules, timeouts.

use super::*;
use serde_json::json;

#[test]
fn modules_follow_reloaded_config() {
    let bus = EventBus::new(ModulesConfig::default());
    let noop = |ctx| async move { Ok(ctx) };
    assert!(bus.on("after:1c.import", noop).is_err());
    let catalog = ModulesConfig {
        catalog: true,
        ..ModulesConfig::default()
    };
    bus.set_modules(catalog);
    bus.on("after:1c.import", noop).unwrap();
    bus.on("after:element.save", noop).unwrap();
    bus.set_modules(ModulesConfig::default());
    assert!(
        !bus.has_handlers("after:1c.import"),
        "handlers of a disabled module are removed"
    );
    assert!(bus.has_handlers("after:element.save"));
}

#[tokio::test]
async fn handler_changes_data_and_cancels() {
    let bus = EventBus::new(ModulesConfig::default());
    bus.on("before:element.save", |mut ctx| async move {
        ctx.data["name"] = json!("changed");
        Ok(ctx)
    })
    .unwrap();
    bus.on("before:element.save", |mut ctx| async move {
        ctx.cancel("not allowed");
        Ok(ctx)
    })
    .unwrap();
    let out = bus
        .emit_sync("before:element.save", EventCtx::new(json!({"name": "a"})))
        .await;
    assert_eq!(out.data["name"], "changed");
    assert_eq!(out.cancelled.as_deref(), Some("not allowed"));
}

#[tokio::test]
async fn slow_or_failing_handler_keeps_original_data() {
    let bus = EventBus::new(ModulesConfig::default()).with_sync_timeout(Duration::from_millis(10));
    bus.on("before:page.render", |mut ctx| async move {
        ctx.data["x"] = json!(2);
        tokio::time::sleep(Duration::from_secs(5)).await;
        Ok(ctx)
    })
    .unwrap();
    bus.on("before:page.render", |_| async {
        Err("failure".to_owned())
    })
    .unwrap();
    let out = bus
        .emit_sync("before:page.render", EventCtx::new(json!({"x": 1})))
        .await;
    assert_eq!(out.data["x"], 1);
    assert!(out.cancelled.is_none());
}

#[tokio::test]
async fn validates_names_and_modules() {
    let bus = EventBus::new(ModulesConfig::default());
    let noop = |ctx: EventCtx| async move { Ok(ctx) };
    assert_eq!(
        bus.on("before:element.sav", noop),
        Err(EventError::Unknown("before:element.sav".into()))
    );
    assert_eq!(
        bus.on("calc:price", noop),
        Err(EventError::ModuleDisabled("calc:price".into()))
    );
    let shop = EventBus::new(ModulesConfig {
        catalog: true,
        shop: true,
        ..ModulesConfig::default()
    });
    assert!(shop.on("calc:price", noop).is_ok());
}

#[tokio::test]
async fn after_handlers_run_in_background() {
    let bus = EventBus::new(ModulesConfig::default());
    let (tx, rx) = tokio::sync::oneshot::channel();
    let tx = std::sync::Mutex::new(Some(tx));
    bus.on("after:element.save", move |ctx| {
        let tx = tx.lock().unwrap().take();
        async move {
            if let Some(tx) = tx {
                let _ = tx.send(ctx.data["id"].clone());
            }
            Ok(ctx)
        }
    })
    .unwrap();
    for handle in bus.emit_after("after:element.save", json!({"id": 7})) {
        handle.await.unwrap();
    }
    assert_eq!(rx.await.unwrap(), 7);
}
