//! Infoblock types: `settings/iblock_types.toml`. A type groups infoblocks
//! in the "Content" menu and sets section and element labels. An infoblock names its type
//! with the `type_id` key; a type missing from the file exists implicitly, with its code as the name.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::diag::{line_of_offset, Diagnostic};
use crate::schema::{is_code, IblockSchema};

/// Types file relative to the project root.
pub const TYPES_FILE: &str = "settings/iblock_types.toml";
pub const DEFAULT_SORT: u32 = 500;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IblockType {
    pub id: String,
    pub name: String,
    #[serde(default = "default_sort")]
    pub sort: u32,
    /// A tree classifier of elements by sections.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub sections: bool,
    /// Label of the sections menu item; "Sections" by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sections_name: Option<String>,
    /// Label of the elements menu item; "Elements" by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elements_name: Option<String>,
}

fn default_sort() -> u32 {
    DEFAULT_SORT
}
fn yes() -> bool {
    true
}
fn is_true(v: &bool) -> bool {
    *v
}

impl IblockType {
    /// A type missing from the file: the name is the code with a capital letter.
    pub fn implicit(id: &str) -> Self {
        let mut chars = id.chars();
        let name = chars
            .next()
            .map(|c| c.to_uppercase().chain(chars).collect())
            .unwrap_or_default();
        Self {
            id: id.to_owned(),
            name,
            sort: DEFAULT_SORT,
            sections: true,
            sections_name: None,
            elements_name: None,
        }
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TypesFile {
    #[serde(default, rename = "type")]
    types: Vec<IblockType>,
}

pub fn path(root: &Path) -> PathBuf {
    root.join(TYPES_FILE)
}

pub fn parse(text: &str) -> Result<Vec<IblockType>, toml::de::Error> {
    Ok(toml::from_str::<TypesFile>(text)?.types)
}

/// File text: types by sort, then by code.
pub fn to_toml(types: &[IblockType]) -> Result<String, toml::ser::Error> {
    let mut types = types.to_vec();
    types.sort_by(|a, b| (a.sort, &a.id).cmp(&(b.sort, &b.id)));
    Ok(format!(
        "# Infoblock types. Edit the file by hand or in the admin:\n\
         # Content → Infoblocks → Infoblock types.\n\n{}",
        toml::to_string(&TypesFile { types })?
    ))
}

/// Reads the types file; no file means no declared types.
pub fn load(root: &Path, diags: &mut Vec<Diagnostic>) -> Vec<IblockType> {
    let text = match std::fs::read_to_string(path(root)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => {
            diags.push(Diagnostic::error(
                "BX210",
                TYPES_FILE,
                format!("the file cannot be read: {e}"),
            ));
            return Vec::new();
        }
    };
    let types = match parse(&text) {
        Ok(types) => types,
        Err(e) => {
            let line = e.span().map(|s| line_of_offset(&text, s.start));
            diags
                .push(Diagnostic::error("BX210", TYPES_FILE, e.message().to_owned()).at_line(line));
            return Vec::new();
        }
    };
    for (i, t) in types.iter().enumerate() {
        if !is_code(&t.id) {
            diags.push(Diagnostic::error(
                "BX210",
                TYPES_FILE,
                format!("type \"{}\": Latin letters, digits and _ are allowed", t.id),
            ));
        }
        if types[..i].iter().any(|o| o.id == t.id) {
            diags.push(Diagnostic::error(
                "BX210",
                TYPES_FILE,
                format!("type \"{}\" is declared twice", t.id),
            ));
        }
    }
    types
}

/// Infoblock type: `type_id` or, if absent, the infoblock code.
pub fn type_of(schema: &IblockSchema) -> &str {
    schema.header.type_id.as_deref().unwrap_or(schema.code())
}

/// Declared types and implicit ones from infoblocks' `type_id`; by sort and code.
pub fn all(declared: &[IblockType], iblocks: &[IblockSchema]) -> Vec<IblockType> {
    let mut out = declared.to_vec();
    for schema in iblocks {
        let id = type_of(schema);
        if !out.iter().any(|t| t.id == id) {
            out.push(IblockType::implicit(id));
        }
    }
    out.sort_by(|a, b| (a.sort, &a.id).cmp(&(b.sort, &b.id)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_keeps_defaults_short() {
        let text = "[[type]]\nid = \"news\"\nname = \"News\"\n\n[[type]]\nid = \"info\"\nname = \"Reference\"\nsort = 100\nsections = false\n";
        let types = parse(text).unwrap();
        assert_eq!(types.len(), 2);
        assert!(types[0].sections);
        assert_eq!(types[0].sort, DEFAULT_SORT);
        let back = to_toml(&types).unwrap();
        assert_eq!(parse(&back).unwrap()[0].id, "info");
        assert!(!back.contains("sections = true"));
    }
}
