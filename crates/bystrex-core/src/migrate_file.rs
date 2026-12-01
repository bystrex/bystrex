//! Files of the previous site. `MediaRecord` is an element or property file;
//! `FileRecord` is a file from the uploads folder referenced by the previous site's texts
//! (`<img src="/upload/medialibrary/…">`, a price list link in an article). Fetching
//! puts the file itself into `data/upload/` at the same path, and the site serves it at
//! the previous address; it does not go into the media library.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileRecord {
    /// Path in the uploads folder: `medialibrary/1a2/plan.png`.
    pub path: String,
    #[serde(default)]
    pub size: Option<i64>,
    #[serde(default)]
    pub sha256: Option<String>,
    /// The exporter's signature: on `step=file` it serves only paths it signed.
    #[serde(default)]
    pub sign: String,
}

/// A file of the previous site: an element image or a file property value.
/// The content lies in the project's uploads folder at `path`; the record describes it.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct MediaRecord {
    /// File ID in the previous system; element images refer to it.
    pub id: i64,
    /// Path in the uploads folder: `iblock/3a1/promo.jpg` → address `/upload/iblock/3a1/promo.jpg`.
    pub path: String,
    /// Original file name; by default, the last part of the path.
    #[serde(default)]
    pub name: Option<String>,
    /// For reference: on import the type is determined by the `path` extension.
    #[serde(default)]
    pub mime: Option<String>,
    #[serde(default)]
    pub size: Option<i64>,
    #[serde(default)]
    pub width: Option<i64>,
    #[serde(default)]
    pub height: Option<i64>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
}
