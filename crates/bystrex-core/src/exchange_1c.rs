//! `[exchange_1c]` in `bystrex.toml`: 1C exchange settings
//! (the "Catalog" tab).

use serde::{Deserialize, Serialize};

/// What to do with products and groups missing from a full export.
/// There is no deletion: an erroneous partial export would wipe the catalog irreversibly,
/// while a deactivated product comes back with the next export.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Missing {
    /// Nothing: everything that ever came from 1C stays on the site.
    None,
    /// Deactivate.
    #[default]
    Deactivate,
}

/// Limits of the file part 1C sends in one request: the part is read
/// into memory whole.
pub const MIN_FILE_LIMIT: u64 = 64 << 10;
pub const MAX_FILE_LIMIT: u64 = 16 << 20;
pub const DEFAULT_FILE_LIMIT: u64 = 1 << 20;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExchangeConfig {
    /// Products missing from a full export, and `mode=deactivate`.
    #[serde(default)]
    pub missing_elements: Missing,
    /// Groups missing from a full export.
    #[serde(default)]
    pub missing_sections: Missing,
    /// File part size in bytes (`file_limit` in the `init` response).
    #[serde(default = "default_file_limit")]
    pub file_limit: u64,
    /// Accept archives: `zip=yes` in the `init` response.
    #[serde(default = "yes")]
    pub zip: bool,
    /// Record exchange sessions in `data/1c_sessions/` for protocol tests.
    /// The password, cookie and `sessid` are not recorded; file bodies are,
    /// so record an exchange with a test 1C database.
    #[serde(default)]
    pub record: bool,
}

fn default_file_limit() -> u64 {
    DEFAULT_FILE_LIMIT
}

fn yes() -> bool {
    true
}

impl Default for ExchangeConfig {
    fn default() -> Self {
        Self {
            missing_elements: Missing::default(),
            missing_sections: Missing::default(),
            file_limit: DEFAULT_FILE_LIMIT,
            zip: true,
            record: false,
        }
    }
}

impl ExchangeConfig {
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !(MIN_FILE_LIMIT..=MAX_FILE_LIMIT).contains(&self.file_limit) {
            out.push(format!(
                "exchange_1c.file_limit = {} — from {MIN_FILE_LIMIT} to {MAX_FILE_LIMIT} bytes",
                self.file_limit
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn defaults_and_limits() {
        let config = Config::parse("").unwrap_or_default();
        assert_eq!(config.exchange_1c, ExchangeConfig::default());
        assert_eq!(config.exchange_1c.missing_elements, Missing::Deactivate);

        let text = "[exchange_1c]\nmissing_elements = \"none\"\nfile_limit = 1\nzip = false\n";
        let config = Config::parse(text).unwrap_or_default();
        assert_eq!(config.exchange_1c.missing_elements, Missing::None);
        assert_eq!(config.exchange_1c.missing_sections, Missing::Deactivate);
        assert!(!config.exchange_1c.zip);
        assert!(!config.exchange_1c.record);
        assert!(config
            .problems()
            .iter()
            .any(|p| p.contains("exchange_1c.file_limit")));
    }

    #[test]
    fn delete_is_not_offered() {
        let text = "[exchange_1c]\nmissing_elements = \"delete\"\n";
        assert!(Config::parse(text).is_err());
        assert!(Config::parse("[exchange_1c]\nunknown = 1\n").is_err());
    }
}
