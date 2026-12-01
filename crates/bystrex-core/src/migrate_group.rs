//! User group migration: the `group` record is a group of the previous site
//! (`CGroup`) with module permissions. A group keeps
//! its previous ID if it is free: migrated code checks membership by ID
//! (`$USER->IsInGroup(5)`). Bitrix groups 1 and 2, "Administrators" and "All
//! users", match the Bystrex system groups.
//!
//! Records are untrusted: lengths, the group code, modules and permission letters are checked;
//! an invalid permission is dropped with a checklist item.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::Deserialize;

use crate::migrate_audit::{code, more, MAX_ITEMS};

const MAX_TEXT: usize = 4096;
const MAX_RIGHTS: usize = 500;

fn default_sort() -> i64 {
    100
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupRecord {
    /// Group ID in 1C-Bitrix.
    pub id: i64,
    /// Symbolic identifier (`STRING_ID`).
    #[serde(default)]
    pub code: Option<String>,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "yes")]
    pub active: bool,
    #[serde(default = "default_sort")]
    pub sort: i64,
    /// Module permissions: module → letter (`main` → `R`).
    #[serde(default)]
    pub rights: BTreeMap<String, String>,
}

/// Group permissions on an infoblock: previous group ID → letter.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IblockRightsRecord {
    /// Infoblock code.
    pub iblock: String,
    #[serde(default)]
    pub rights: BTreeMap<String, String>,
    /// Permissions the exporter did not migrate: not to groups, on sections, on elements.
    #[serde(default)]
    pub skipped: Vec<String>,
}

/// Checklist line about an infoblock permission that was not migrated.
pub fn iblock_note(iblock: &str, what: &str, why: &str) -> String {
    format!(
        "- [ ] infoblock {}: right {} not migrated — {why}",
        code(iblock),
        code(what)
    )
}

/// The group's symbolic identifier, as in the group form in the admin.
pub fn is_group_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= 100
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Bitrix module code: `main`, `iblock`, `acme.delivery`.
pub fn is_module(module: &str) -> bool {
    !module.is_empty()
        && module.len() <= 50
        && module
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.')
}

/// Permission letter: one uppercase ASCII letter.
pub fn is_letter(letter: &str) -> bool {
    letter.len() == 1 && letter.chars().all(|c| c.is_ascii_uppercase())
}

impl GroupRecord {
    /// Why the record is not migrated.
    pub fn invalid(&self) -> Option<String> {
        if self.id <= 0 {
            return Some("a positive id is required".into());
        }
        let name = self.name.trim();
        if name.is_empty() || name.len() > MAX_TEXT || name.chars().any(char::is_control) {
            return Some("empty or invalid name".into());
        }
        if self.description.len() > MAX_TEXT || self.rights.len() > MAX_RIGHTS {
            return Some("the description or the rights list is too long".into());
        }
        None
    }

    /// Valid permissions and checklist lines about dropped ones.
    pub fn rights(&self) -> (Vec<(String, String)>, Vec<String>) {
        let mut good = Vec::new();
        let mut notes = Vec::new();
        for (module, letter) in &self.rights {
            if is_module(module) && is_letter(letter) {
                good.push((module.clone(), letter.clone()));
            } else {
                notes.push(format!(
                    "- [ ] group {}: right {} on module {} not migrated",
                    self.id,
                    code(letter),
                    code(module)
                ));
            }
        }
        (good, notes)
    }
}

/// Checklist line: the group got a different ID.
pub fn moved_note(legacy: i64, id: i64, name: &str) -> String {
    let name = name.replace(['\n', '\r', '`'], " ");
    format!(
        "- [ ] group {legacy} \"{name}\": ID {legacy} is taken, the new ID is {id}; fix \
         the `IsInGroup({legacy})` checks and group lists in the migrated code"
    )
}

/// The highest permission migrated to the "All users" group: the owner grants
/// write access to anonymous visitors themselves.
pub const EVERYONE_MAX: &str = "R";

/// Why an "All users" permission above read is not migrated.
pub const EVERYONE_WHY: &str = "above read for anonymous users; grant it by hand if needed";

/// Checklist line: the "All users" group permission was not migrated.
pub fn everyone_note(module: &str, letter: &str) -> String {
    format!(
        "- [ ] group \"All users\": right {} on module {} not migrated — {EVERYONE_WHY}",
        code(letter),
        code(module)
    )
}

/// Checklist line: the symbolic identifier was not migrated.
pub fn code_note(legacy: i64, group_code: &str) -> String {
    format!(
        "- [ ] group {legacy}: symbolic ID {} is invalid or taken — not migrated",
        code(group_code)
    )
}

/// The `MIGRATION.md` section about groups.
pub fn checklist(notes: &[String]) -> Option<String> {
    if notes.is_empty() {
        return None;
    }
    let mut out = String::from("## User groups\n\n");
    for note in notes.iter().take(MAX_ITEMS) {
        let _ = writeln!(out, "{note}");
    }
    more(&mut out, notes.len());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rights_and_names_are_checked() {
        let record: GroupRecord = serde_json::from_value(serde_json::json!({
            "id": 5, "name": "Editors",
            "rights": {"main": "R", "iblock": "W", "../x": "W", "form": "WW", "sale": "<"}
        }))
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            (record.active, record.sort, record.invalid()),
            (true, 100, None)
        );
        let (good, notes) = record.rights();
        assert_eq!(
            good,
            [("iblock".into(), "W".into()), ("main".into(), "R".into())]
        );
        assert_eq!(notes.len(), 3, "{notes:?}");
        let bad = GroupRecord {
            name: "a\nb".into(),
            ..record.clone()
        };
        assert!(bad.invalid().is_some());
        assert!(GroupRecord { id: 0, ..record }.invalid().is_some());
        assert_eq!(moved_note(5, 7, "x`\n## y").lines().count(), 1);
    }
}
