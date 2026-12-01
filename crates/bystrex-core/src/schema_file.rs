//! Schema file on disk: `schema/<code>.toml` and `schema/<code>.auto.toml`.

use serde::{Deserialize, Serialize};

use crate::schema::{IblockHeader, Landing, PropertySchema, ReferenceSchema};

/// Contents of one schema file.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SchemaFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iblock: Option<IblockHeader>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<ReferenceSchema>,
    /// Offers: parsed by the "Catalog" module.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offers: Option<toml::Value>,
    #[serde(default, rename = "property", skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<PropertySchema>,
    /// Filter landing pages: only in the manual file.
    #[serde(default, rename = "landing", skip_serializing_if = "Vec::is_empty")]
    pub landings: Vec<Landing>,
}

pub const AUTO_HEADER: &str =
    "# This file is written by the Bystrex core (import and 1C exchange). Do not edit it by hand:\n\
# describe your own properties and settings in the file without the .auto suffix.\n\n";

impl SchemaFile {
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// Text of the manual file `schema/<code>.toml`, as the admin writes it.
    pub fn to_manual_toml(&self) -> Result<String, toml::ser::Error> {
        toml::to_string(self)
    }

    /// `.auto.toml` text with a warning header.
    pub fn to_auto_toml(&self) -> Result<String, toml::ser::Error> {
        Ok(format!("{AUTO_HEADER}{}", toml::to_string(self)?))
    }
}

/// Manual schema file of an infoblock or reference table.
pub fn manual_path(root: &std::path::Path, code: &str) -> std::path::PathBuf {
    root.join("schema").join(format!("{code}.toml"))
}

/// File name → (infoblock or reference table code, whether it is an `.auto` file).
pub fn split_name(file_name: &str) -> Option<(&str, bool)> {
    let stem = file_name.strip_suffix(".toml")?;
    Some(match stem.strip_suffix(".auto") {
        Some(base) => (base, true),
        None => (stem, false),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_file_roundtrip() {
        let text = r##"
[iblock]
code = "news"
name = "News"
url_element = "#SITE_DIR#/news/#ELEMENT_CODE#/"

[[property]]
code = "SOURCE"
name = "Source"
type = "string"
"##;
        let file = SchemaFile::parse(text).unwrap();
        let again = SchemaFile::parse(&file.to_auto_toml().unwrap()).unwrap();
        assert_eq!(file, again);
        assert_eq!(split_name("news.auto.toml"), Some(("news", true)));
        assert_eq!(split_name("news.toml"), Some(("news", false)));
        assert_eq!(split_name("readme.md"), None);
    }

    #[test]
    fn unknown_keys_are_rejected() {
        assert!(SchemaFile::parse("[iblock]\ncode='a'\nname='b'\nurl_elemnt='/'\n").is_err());
    }
}
