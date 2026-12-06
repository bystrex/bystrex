//! `[delivery.cdek]` in `bystrex.toml`: delivery by СДЭК. The secret is never
//! in the file: the file names the environment variable that holds it.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DeliveryConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cdek: Option<CdekConfig>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CdekConfig {
    /// The integration account (client id).
    pub account: String,
    /// The environment variable with the secret.
    #[serde(default = "default_secret_env")]
    pub secret_env: String,
    /// The API address; the real one by default. The test environment or a test server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    /// The postal code parcels are sent from.
    pub from_postal: String,
    /// The СДЭК office parcels are handed in at (tariffs "from office").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shipment_point: Option<String>,
    /// The address a courier picks parcels up from (tariffs "from door").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_address: Option<String>,
    /// Tariff to a pickup point, for example 136; none: not offered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_point: Option<u32>,
    /// Tariff to the door, for example 137; none: not offered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_door: Option<u32>,
    /// Weight of a product without its own, grams.
    #[serde(default = "default_weight")]
    pub default_weight: u32,
}

fn default_secret_env() -> String {
    "BYSTREX_CDEK_SECRET".to_owned()
}

fn default_weight() -> u32 {
    500
}

impl CdekConfig {
    pub fn secret(&self) -> Option<String> {
        std::env::var(&self.secret_env)
            .ok()
            .filter(|s| !s.is_empty())
    }
}
