//! Mail and SMS event migration: `mail_type` records (event types of
//! the previous site) and `mail_template` records (mail and SMS templates). The import writes
//! them to the database; on a repeat a template is recognized by `xml_id`.
//!
//! Records are untrusted: the event code, lengths and kind are checked. PHP in a template
//! is not executed: such a template is migrated disabled and goes into
//! the checklist. The built-in Bystrex template for the same event is disabled so
//! the email does not go out twice.

use std::fmt::Write as _;

use serde::Deserialize;

use crate::migrate_audit::{code, more, MAX_ITEMS};

/// Limit for string fields other than the template text.
pub const MAX_FIELD: usize = 4096;
/// Limit for the template text and the type description.
pub const MAX_BODY: usize = 1 << 20;

fn default_sort() -> i64 {
    100
}

fn yes() -> bool {
    true
}

/// Mail event type (`CEventType`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailTypeRecord {
    /// Event code: `FEEDBACK_FORM`.
    pub code: String,
    pub name: String,
    /// Field description: lines `#FIELD# — what it is`.
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_sort")]
    pub sort: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MailKind {
    #[default]
    Email,
    Sms,
}

impl MailKind {
    pub fn as_str(self) -> &'static str {
        match self {
            MailKind::Email => "email",
            MailKind::Sms => "sms",
        }
    }
}

/// A mail (`CEventMessage`) or SMS template.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailTemplateRecord {
    /// Template key in the previous system: `message:12`, `sms:3`.
    pub xml_id: String,
    /// Event code.
    pub event: String,
    /// `email` or `sms` (`EVENT_TYPE` in Bitrix); the `kind` field is taken by the record kind.
    #[serde(default, rename = "type")]
    pub kind: MailKind,
    #[serde(default = "yes")]
    pub active: bool,
    /// Sender; for SMS, a number or sender name.
    #[serde(default)]
    pub from: String,
    /// Recipient; for SMS, a number.
    #[serde(default)]
    pub to: String,
    #[serde(default)]
    pub cc: String,
    #[serde(default)]
    pub bcc: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub body: String,
    /// The text is HTML.
    #[serde(default)]
    pub html: bool,
}

impl MailTypeRecord {
    /// Why the record is not migrated.
    pub fn invalid(&self) -> Option<String> {
        if self.name.len() > MAX_FIELD || self.description.len() > MAX_BODY {
            return Some("the name or description is too long".into());
        }
        None
    }
}

impl MailTemplateRecord {
    /// Why the record is not migrated.
    pub fn invalid(&self) -> Option<String> {
        let xml_id = self.xml_id.trim();
        if xml_id.is_empty() || xml_id.len() > 255 || xml_id.chars().any(char::is_control) {
            return Some("empty or invalid xml_id".into());
        }
        let long = [&self.from, &self.to, &self.cc, &self.bcc, &self.subject]
            .iter()
            .any(|f| f.len() > MAX_FIELD);
        if long || self.body.len() > MAX_BODY {
            return Some("a field is too long".into());
        }
        None
    }

    /// The template has PHP inserts: `<?`, `<?=`, `<?php`.
    pub fn has_php(&self) -> bool {
        [
            &self.from,
            &self.to,
            &self.cc,
            &self.bcc,
            &self.subject,
            &self.body,
        ]
        .iter()
        .any(|f| f.contains("<?"))
    }
}

/// Checklist line about a template with PHP.
pub fn php_note(record: &MailTemplateRecord) -> String {
    format!(
        "- [ ] template {} of event {}: PHP in the text — moved disabled, \
         replace the inserts with `#FIELD#` fields and enable it",
        code(&record.xml_id),
        code(&record.event)
    )
}

/// Checklist line about disabled built-in templates.
pub fn replaced_note(event: &str, kind: MailKind, count: u64) -> String {
    let what = match kind {
        MailKind::Email => "mail",
        MailKind::Sms => "SMS",
    };
    format!(
        "- [x] event {}: built-in {what} templates disabled — {count}, \
         messages use the old site's templates",
        code(event)
    )
}

/// The `MIGRATION.md` section about mail events.
pub fn checklist(notes: &[String]) -> Option<String> {
    if notes.is_empty() {
        return None;
    }
    let mut out = String::from("## Mail and SMS events\n\n");
    for note in notes.iter().take(MAX_ITEMS) {
        let _ = writeln!(out, "{note}");
    }
    more(&mut out, notes.len());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template(body: &str) -> MailTemplateRecord {
        serde_json::from_value(serde_json::json!({
            "xml_id": "message:1", "event": "FEEDBACK_FORM", "body": body
        }))
        .unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn php_and_limits() {
        let plain = template("Message from #AUTHOR#");
        assert_eq!(
            (plain.kind, plain.active, plain.invalid()),
            (MailKind::Email, true, None)
        );
        assert!(!plain.has_php());
        assert!(template("<?=$arParams['X']?>").has_php());
        assert!(template(&"x".repeat(MAX_BODY + 1)).invalid().is_some());
        let mut bad = template("");
        bad.xml_id = "a\nb".into();
        assert!(bad.invalid().is_some());
        let note = php_note(&MailTemplateRecord {
            xml_id: "x`\n## y".into(),
            ..plain
        });
        assert_eq!(note.lines().count(), 1, "{note}");
    }
}
