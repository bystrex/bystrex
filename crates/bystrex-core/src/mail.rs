//! Mail and SMS events: sending settings (`[mail]`, `[sms]` in `bystrex.toml`)
//! and substitution of `#FIELD#` macros into email templates.
//!
//! The model is as in the previous system: an event type (`NEW_USER`, `FEEDBACK_FORM`, ...) with
//! a field description and several templates for it. Site code fires the event with fields,
//! and emails for all active templates go out from the queue.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::Config;

/// Event fields: `{"AUTHOR": "John", "TEXT": "..."}`.
pub type Fields = Map<String, Value>;

/// How emails go out.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MailTransport {
    /// `.eml` files in `data/mail/`, for development and checking templates.
    #[default]
    File,
    Smtp,
    /// Do not send: events only accumulate in the queue with the "sent" status.
    None,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SmtpTls {
    /// STARTTLS on port 587.
    #[default]
    Starttls,
    /// TLS from the first byte, port 465.
    Tls,
    /// No encryption: only for a local relay.
    None,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SmtpConfig {
    pub host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// Name of the environment variable with the password: the password is not stored in the settings file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_env: Option<String>,
    #[serde(default)]
    pub tls: SmtpTls,
}

impl SmtpConfig {
    pub fn port(&self) -> u16 {
        self.port.unwrap_or(match self.tls {
            SmtpTls::Starttls => 587,
            SmtpTls::Tls => 465,
            SmtpTls::None => 25,
        })
    }
}

/// How long to keep events in the send log, in days.
pub const DEFAULT_KEEP_DAYS: u32 = 14;

fn default_keep_days() -> u32 {
    DEFAULT_KEEP_DAYS
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MailConfig {
    #[serde(default)]
    pub transport: MailTransport,
    /// `#DEFAULT_EMAIL_FROM#`; `noreply@<site host>` by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Address all outgoing emails are copied to (blind copy).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smtp: Option<SmtpConfig>,
    #[serde(default = "default_keep_days")]
    pub keep_days: u32,
}

impl Default for MailConfig {
    fn default() -> Self {
        Self {
            transport: MailTransport::default(),
            from: None,
            copy_to: None,
            smtp: None,
            keep_days: DEFAULT_KEEP_DAYS,
        }
    }
}

/// How SMS go out. Providers plug in by implementing a sender in `bystrex-web`.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SmsTransport {
    /// `.txt` files in `data/sms/`.
    #[default]
    File,
    None,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SmsConfig {
    #[serde(default)]
    pub transport: SmsTransport,
    /// `#DEFAULT_SMS_FROM#`: the sender name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

/// Host from the site address: `https://shop.example:8443/` → `shop.example`.
pub fn server_name(base_url: &str) -> String {
    let rest = base_url.split_once("://").map_or(base_url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    match host.rsplit_once(':') {
        Some((h, port)) if port.chars().all(|c| c.is_ascii_digit()) => h.to_owned(),
        _ => host.to_owned(),
    }
}

/// System fields available to any template.
pub fn system_fields(config: &Config) -> Fields {
    let server = server_name(&config.site().base_url);
    let from = config
        .mail
        .from
        .clone()
        .unwrap_or_else(|| format!("noreply@{server}"));
    let mut fields = Fields::new();
    fields.insert("SITE_NAME".into(), config.site().name.clone().into());
    fields.insert("SERVER_NAME".into(), server.into());
    fields.insert("DEFAULT_EMAIL_FROM".into(), from.into());
    fields.insert(
        "DEFAULT_SMS_FROM".into(),
        config.sms.from.clone().unwrap_or_default().into(),
    );
    fields.insert(
        "SITE_DIR".into(),
        format!("{}/", config.site().site_dir).into(),
    );
    fields
}

fn as_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "Y" } else { "N" }.to_owned(),
        Value::Array(items) => items.iter().map(as_text).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

fn is_key(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Substitutes `#FIELD#`. An unknown macro stays as is, so a mistake in the
/// template shows in the email, and `#` in plain text is not lost.
pub fn fill(text: &str, fields: &Fields) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('#') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('#') {
            Some(end) if is_key(&after[..end]) => match fields.get(&after[..end]) {
                Some(value) => {
                    out.push_str(&as_text(value));
                    rest = &after[end + 1..];
                }
                None => {
                    out.push_str(&rest[start..start + end + 2]);
                    rest = &after[end + 1..];
                }
            },
            _ => {
                out.push('#');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Template macros in order, without repeats.
pub fn macros(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('#') {
        let after = &rest[start + 1..];
        match after.find('#') {
            Some(end) if is_key(&after[..end]) => {
                let key = after[..end].to_owned();
                if !out.contains(&key) {
                    out.push(key);
                }
                rest = &after[end + 1..];
            }
            _ => rest = after,
        }
    }
    out
}

/// Addresses from the string `a@x, b@y; c@z`.
pub fn addresses(text: &str) -> Vec<String> {
    text.split([',', ';'])
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .map(str::to_owned)
        .collect()
}

/// An email or SMS from a template, before and after field substitution.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Letter {
    pub from: String,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
    pub html: bool,
}

impl Letter {
    pub fn fill(&self, fields: &Fields) -> Letter {
        Letter {
            from: fill(&self.from, fields),
            to: fill(&self.to, fields),
            cc: fill(&self.cc, fields),
            bcc: fill(&self.bcc, fields),
            subject: fill(&self.subject, fields),
            body: fill(&self.body, fields),
            html: self.html,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fields(value: Value) -> Fields {
        value.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn macros_are_filled() {
        let f = fields(json!({"NAME": "John", "N": 3, "OK": true, "TAGS": ["a", "b"]}));
        assert_eq!(
            fill("Hello, #NAME#! Order No. #N# (#OK#) #TAGS#", &f),
            "Hello, John! Order No. 3 (Y) a, b"
        );
        assert_eq!(fill("#UNKNOWN# and #NAME#", &f), "#UNKNOWN# and John");
        assert_eq!(
            fill("Subject: #NAME#, #UNKNOWN#!", &f),
            "Subject: John, #UNKNOWN#!"
        );
        assert_eq!(
            fill("color #fff, No. # 5 #NAME#", &f),
            "color #fff, No. # 5 John"
        );
        assert_eq!(fill("##NAME##", &f), "#John#");
        assert_eq!(macros("#A# #B# #A# # x"), vec!["A", "B"]);
    }

    #[test]
    fn server_and_addresses() {
        assert_eq!(server_name("https://shop.example:8443/x"), "shop.example");
        assert_eq!(server_name("http://localhost:8080"), "localhost");
        assert_eq!(addresses(" a@x.ru, b@y.ru;; "), vec!["a@x.ru", "b@y.ru"]);
        let config = Config::default();
        let system = system_fields(&config);
        assert_eq!(system["DEFAULT_EMAIL_FROM"], "noreply@localhost");
    }
}
