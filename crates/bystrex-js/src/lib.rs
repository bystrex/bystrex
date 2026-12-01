//! Bystrex plugins: JavaScript in a QuickJS sandbox.
//!
//! Every `local/php_interface/*.js` file and every `local/modules/<id>/` module runs in its own thread with its own runtime:
//! a memory limit, a deadline on every call (an infinite loop is interrupted),
//! no file system and no network. A plugin subscribes to bus events
//! (`bystrex.on`) and reaches data through host functions (`bystrex.iblock.*`).

mod attach;
mod deadline;
mod errors;
mod loader;
mod modifiers;
mod sandbox;

use std::time::Duration;

pub use attach::{attach, PLUGIN_GROUP};
pub use loader::{load_components, load_dir};
pub use modifiers::{load_modifiers, modifier_folders};
pub use sandbox::{load_source, load_sources, Plugin};

/// Plugin host functions: reading and writing core data. Called from the plugin
/// thread, which blocks until the reply.
pub trait Host: Send + Sync + 'static {
    fn call(&self, method: &str, args: serde_json::Value) -> Result<serde_json::Value, String>;
}

/// Host without data: every host function returns an error.
pub struct NoHost;

impl Host for NoHost {
    fn call(&self, method: &str, _: serde_json::Value) -> Result<serde_json::Value, String> {
        Err(format!("{method}: not available in this mode"))
    }
}

/// Sandbox limits.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Runtime memory of one plugin, in bytes.
    pub memory: usize,
    /// Time to load a plugin file.
    pub load: Duration,
    /// Time for `before:*` and `calc:*` handlers.
    pub sync: Duration,
    /// Time for `after:*` handlers.
    pub after: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            memory: 64 * 1024 * 1024,
            load: Duration::from_secs(1),
            sync: bystrex_core::events::DEFAULT_SYNC_TIMEOUT,
            after: Duration::from_secs(10),
        }
    }
}

/// Plugin error: file relative to the project root, line (if known) and message.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{file}{}: {message}", line.map(|l| format!(":{l}")).unwrap_or_default())]
pub struct PluginError {
    pub file: String,
    pub line: Option<u32>,
    pub message: String,
}

impl PluginError {
    /// Subscription to an event that does not exist or is disabled together with its module.
    pub fn is_unknown_event(&self) -> bool {
        self.message.contains("event \"")
    }

    /// Event name from a subscription error.
    pub fn event_name(&self) -> Option<&str> {
        let start = self.message.find("event \"")? + "event \"".len();
        let len = self.message[start..].find('"')?;
        Some(&self.message[start..start + len])
    }
}
