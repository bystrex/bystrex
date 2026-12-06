//! `[https]` in `bystrex.toml`: built-in HTTPS with certificates from an ACME
//! service (Let's Encrypt by default). Certificates are requested only for the
//! domains listed here, never for a name a request brings.

use serde::{Deserialize, Serialize};

/// Let's Encrypt production directory.
pub const LETS_ENCRYPT: &str = "https://acme-v02.api.letsencrypt.org/directory";

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HttpsConfig {
    /// Domains of the certificate; empty: built-in HTTPS is off.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub domains: Vec<String>,
    /// Contact address for the ACME account (expiry notices).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// ACME directory address; Let's Encrypt by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
    /// PEM file with the root of a private or test ACME server, for example Pebble.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_root: Option<String>,
    /// `Strict-Transport-Security` on HTTPS answers.
    #[serde(default)]
    pub hsts: bool,
    /// Address of the HTTPS listener.
    #[serde(default = "default_https_bind")]
    pub bind: String,
    /// Address of the HTTP listener: ACME checks and the redirect to HTTPS.
    #[serde(default = "default_http_bind")]
    pub http_bind: String,
}

fn default_https_bind() -> String {
    "0.0.0.0:443".into()
}

fn default_http_bind() -> String {
    "0.0.0.0:80".into()
}

impl HttpsConfig {
    pub fn enabled(&self) -> bool {
        !self.domains.is_empty()
    }

    pub fn directory(&self) -> &str {
        self.directory.as_deref().unwrap_or(LETS_ENCRYPT)
    }

    /// Problems of the settings: bad domain names, a non-HTTPS directory.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        for d in &self.domains {
            if !valid_domain(d) {
                out.push(format!("https.domains: \"{d}\" is not a domain name"));
            }
        }
        if let Some(dir) = &self.directory {
            if !dir.starts_with("https://") {
                out.push("https.directory must be an https:// address".into());
            }
        }
        out
    }
}

/// A lowercase DNS name with at least two labels, no wildcard, no port.
pub fn valid_domain(name: &str) -> bool {
    name.len() <= 253
        && name.contains('.')
        && name.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

#[cfg(test)]
mod tests {
    use super::valid_domain;

    #[test]
    fn domains() {
        for ok in ["example.ru", "www.example.ru", "xn--d1acufc.xn--p1ai"] {
            assert!(valid_domain(ok), "{ok}");
        }
        for bad in [
            "localhost",
            "*.example.ru",
            "Example.ru",
            "a..ru",
            "a.ru:443",
            "-a.ru",
            "",
        ] {
            assert!(!valid_domain(bad), "{bad}");
        }
    }
}
