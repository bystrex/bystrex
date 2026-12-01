//! Web form migration: `kind:"form"` records, the forms of the previous site's
//! web forms module, become `forms/<code>.toml` files (`forms.rs`). The form code is
//! its symbolic identifier (SID), the field code is the question SID: migrated
//! `FORM_FILLING_<SID>` email templates with `#<question SID>#` fields work as
//! before. The previous form ID is kept: a `bitrix:form.result.new` call with
//! `WEB_FORM_ID` finds the form by it.
//!
//! Records are untrusted: the code, fields and lengths are checked. An existing form
//! file is not overwritten. Submission results are not migrated.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::forms::{self, FormDef, FormField};
use crate::migrate_audit::{code, more, MAX_ITEMS};

const MAX_TEXT: usize = 4096;
const MAX_FIELDS: usize = 200;
const MAX_OPTIONS: usize = 500;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormRecord {
    /// The form's symbolic identifier, also the file name.
    pub code: String,
    /// Form ID in the previous system.
    #[serde(default)]
    pub id: Option<i64>,
    pub name: String,
    #[serde(default)]
    pub button: Option<String>,
    #[serde(default)]
    pub fields: Vec<FormField>,
    /// Questions the exporter could not migrate, with the reason.
    #[serde(default)]
    pub skipped: Vec<String>,
}

/// Form migration outcome.
#[derive(Debug, Default)]
pub struct Written {
    pub files: Vec<PathBuf>,
    /// `MIGRATION.md` checklist lines.
    pub notes: Vec<String>,
    pub errors: Vec<String>,
}

fn too_long(record: &FormRecord) -> bool {
    record.name.len() > MAX_TEXT
        || record.button.as_ref().is_some_and(|b| b.len() > MAX_TEXT)
        || record.fields.len() > MAX_FIELDS
        || record.fields.iter().any(|f| {
            f.title.len() > MAX_TEXT
                || f.options.len() > MAX_OPTIONS
                || f.options.iter().any(|o| o.len() > MAX_TEXT)
                || f.default.as_ref().is_some_and(|d| d.len() > MAX_TEXT)
        })
}

/// Writes `forms/<code>.toml` from the records.
pub fn write(root: &Path, records: Vec<FormRecord>) -> Written {
    let mut out = Written::default();
    for record in records {
        if !forms::is_code(&record.code) {
            out.errors
                .push(format!("form {}: invalid code", record.code.escape_debug()));
            continue;
        }
        let at = code(&record.code);
        if too_long(&record) {
            out.errors.push(format!("form {at}: too large"));
            continue;
        }
        for skipped in record.skipped.iter().take(MAX_FIELDS) {
            out.notes.push(format!(
                "- [ ] form {at}: question {} not moved",
                code(skipped)
            ));
        }
        let def = FormDef {
            name: record.name.split_whitespace().collect::<Vec<_>>().join(" "),
            id: record.id,
            button: record.button.filter(|b| !b.trim().is_empty()),
            success: None,
            email_to: None,
            fields: record.fields,
        };
        let problems = def.problems();
        if !problems.is_empty() {
            out.errors
                .push(format!("form {at}: {}", problems.join("; ")));
            continue;
        }
        let path = root.join(forms::DIR).join(format!("{}.toml", record.code));
        if std::fs::symlink_metadata(&path).is_ok() {
            out.notes.push(format!(
                "- [ ] {} already existed and was left as is: the old site's form is not written",
                code(&format!("{}/{}.toml", forms::DIR, record.code))
            ));
            continue;
        }
        let saved = def.to_toml().map_err(|e| e.to_string()).and_then(|text| {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&path, text).map_err(|e| e.to_string())
        });
        match saved {
            Ok(()) => out.files.push(path),
            Err(e) => out.errors.push(format!("form {at}: {e}")),
        }
    }
    out
}

/// The `MIGRATION.md` section about forms.
pub fn checklist(written: &Written) -> Option<String> {
    if written.notes.is_empty() {
        return None;
    }
    let mut out = String::from("## Web forms\n\n");
    for note in written.notes.iter().take(MAX_ITEMS) {
        let _ = writeln!(out, "{note}");
    }
    more(&mut out, written.notes.len());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(value: serde_json::Value) -> FormRecord {
        serde_json::from_value(value).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn hostile_forms_are_refused() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let root = tmp.path();
        std::fs::create_dir_all(root.join(forms::DIR)).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(root.join("forms/feedback.toml"), "name = \"Own\"\n")
            .unwrap_or_else(|e| panic!("{e}"));
        let field = serde_json::json!([{"code": "NAME", "title": "Name"}]);
        let written = write(
            root,
            vec![
                record(serde_json::json!({"code": "../evil", "name": "x", "fields": field})),
                record(serde_json::json!({"code": "svc", "name": "x",
                    "fields": [{"code": "bx_hp", "title": "Trap"}]})),
                record(serde_json::json!({"code": "feedback", "name": "Foreign", "fields": field})),
                record(
                    serde_json::json!({"code": "ok", "id": 7, "name": "  Request", "fields": field,
                    "skipped": ["FILE`\n## x"]}),
                ),
            ],
        );
        assert_eq!(written.errors.len(), 2, "{:?}", written.errors);
        assert_eq!(written.files, [root.join("forms/ok.toml")]);
        assert!(!root.join("evil.toml").exists() && !root.join("forms/svc.toml").exists());
        let mine = std::fs::read_to_string(root.join("forms/feedback.toml"));
        assert_eq!(mine.ok().as_deref(), Some("name = \"Own\"\n"));
        let saved = std::fs::read_to_string(root.join("forms/ok.toml")).unwrap_or_default();
        let def = FormDef::parse(&saved).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((def.name.as_str(), def.id), ("Request", Some(7)));
        let text = checklist(&written).unwrap_or_default();
        assert_eq!(text.matches("\n- [ ]").count(), 2, "{text}");
        assert!(!text.contains("\n## x"), "{text}");
    }
}
