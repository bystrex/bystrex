//! `[payment]` in `bystrex.toml`: the shop's payment provider. The secret key
//! is never in the file: the file names the environment variable that holds it.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PaymentConfig {
    /// `yookassa`; empty means no online payment.
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub shop_id: String,
    /// The environment variable with the secret key.
    #[serde(default = "default_secret_env")]
    pub secret_env: String,
    /// The provider API address; the real one by default. For a test server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    /// Send a 54-FZ receipt with each payment. The buyer's e-mail and phone
    /// then go to the provider: the law requires them in the receipt.
    #[serde(default)]
    pub receipts: bool,
    /// VAT code of receipt rows: 1 — no VAT, 4 — 20% and so on.
    #[serde(default = "default_vat")]
    pub vat_code: u8,
    #[serde(default = "default_subject")]
    pub payment_subject: String,
    #[serde(default = "default_mode")]
    pub payment_mode: String,
}

fn default_secret_env() -> String {
    "BYSTREX_PAYMENT_SECRET".to_owned()
}

fn default_vat() -> u8 {
    1
}

fn default_subject() -> String {
    "commodity".to_owned()
}

fn default_mode() -> String {
    "full_payment".to_owned()
}

impl Default for PaymentConfig {
    fn default() -> Self {
        Self {
            provider: String::new(),
            shop_id: String::new(),
            secret_env: default_secret_env(),
            api: None,
            receipts: false,
            vat_code: default_vat(),
            payment_subject: default_subject(),
            payment_mode: default_mode(),
        }
    }
}

impl PaymentConfig {
    pub fn enabled(&self) -> bool {
        !self.provider.is_empty()
    }

    /// The secret key from the environment.
    pub fn secret(&self) -> Option<String> {
        std::env::var(&self.secret_env)
            .ok()
            .filter(|s| !s.is_empty())
    }
}
