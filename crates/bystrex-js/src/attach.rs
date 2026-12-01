//! Subscribing plugins to the event bus.

use std::sync::Arc;

use bystrex_core::events::EventBus;

use crate::{Plugin, PluginError};

/// A group of plugin handlers on the bus: replaced as a whole on reload.
pub const PLUGIN_GROUP: &str = "plugins";

/// Replaces the plugin handlers on the bus with new ones.
pub fn attach(bus: &EventBus, plugins: &[Arc<Plugin>]) -> Vec<PluginError> {
    bus.clear_group(PLUGIN_GROUP);
    let mut errors = Vec::new();
    for plugin in plugins {
        for event in plugin.events.clone() {
            let p = plugin.clone();
            let name = event.clone();
            let subscribed = bus.on_in(PLUGIN_GROUP, &event, move |ctx| {
                let p = p.clone();
                let name = name.clone();
                async move { p.dispatch(&name, ctx).await }
            });
            if let Err(error) = subscribed {
                errors.push(PluginError {
                    file: plugin.file.clone(),
                    line: None,
                    message: error.to_string(),
                });
            }
        }
    }
    errors
}
