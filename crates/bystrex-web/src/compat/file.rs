//! The file array: element images and values
//! of file properties. Numbers as strings, the path is `/upload/<SUBDIR>/<FILE_NAME>`.

use std::collections::HashMap;

use bystrex_core::compat::dates;
use bystrex_db::media::{self, Item};
use bystrex_db::{Db, DbError};
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde_json::{json, Map, Value};

/// Characters that stay in the file address as is.
const PATH: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Media library files loaded for one response.
#[derive(Default)]
pub struct Files {
    by_id: HashMap<i64, Option<Item>>,
    by_path: HashMap<String, Option<Item>>,
}

/// A file property value: a file ID or a path (`/upload/…`).
pub enum FileRef<'a> {
    Id(i64),
    Path(&'a str),
}

impl<'a> FileRef<'a> {
    pub fn parse(raw: &'a Value) -> Option<Self> {
        match raw {
            Value::Number(n) => n.as_i64().map(Self::Id),
            Value::String(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => {
                s.parse().ok().map(Self::Id)
            }
            Value::String(s) if !s.is_empty() => Some(Self::Path(s)),
            _ => None,
        }
    }
}

impl Files {
    pub async fn get(&mut self, db: &Db, file: &FileRef<'_>) -> Result<Option<&Item>, DbError> {
        match file {
            FileRef::Id(id) => {
                if !self.by_id.contains_key(id) {
                    let item = media::get(db, *id).await?;
                    self.by_id.insert(*id, item);
                }
                Ok(self.by_id.get(id).and_then(Option::as_ref))
            }
            FileRef::Path(path) => {
                let inner = path.trim_start_matches("/upload/").to_owned();
                if !self.by_path.contains_key(&inner) {
                    let item = media::by_path(db, &inner).await?;
                    self.by_path.insert(inner.clone(), item);
                }
                Ok(self.by_path.get(&inner).and_then(Option::as_ref))
            }
        }
    }
}

fn s(text: impl Into<String>) -> Value {
    Value::String(text.into())
}

/// The file array without `ALT`/`TITLE`.
pub fn file_array(item: &Item) -> Map<String, Value> {
    let (subdir, name) = item.path.rsplit_once('/').unwrap_or(("", &item.path));
    let raw = item.url();
    let encoded = utf8_percent_encode(&raw, PATH).to_string();
    let size = |v: Option<i64>| s(v.unwrap_or(0).to_string());
    let json = json!({
        "ID": item.id.to_string(),
        "TIMESTAMP_X": dates::full(Some(&item.created_at)),
        "MODULE_ID": "iblock",
        "HEIGHT": size(item.height),
        "WIDTH": size(item.width),
        "FILE_SIZE": item.size.to_string(),
        "CONTENT_TYPE": item.mime,
        "SUBDIR": subdir,
        "FILE_NAME": name,
        "ORIGINAL_NAME": item.name,
        "DESCRIPTION": item.description,
        "HANDLER_ID": null,
        "EXTERNAL_ID": item.sha256.get(..32).unwrap_or(&item.sha256),
        "VERSION_ORIGINAL_ID": null,
        "META": "",
        "SRC": encoded,
        "UNSAFE_SRC": raw,
        "SAFE_SRC": encoded,
    });
    match json {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// An element or section image: the file array with `ALT` and `TITLE` (already
/// escaped) or `false`.
pub fn picture(item: Option<&Item>, alt: &str, title: &str) -> Value {
    let Some(item) = item else {
        return Value::Bool(false);
    };
    let mut map = file_array(item);
    map.insert("ALT".into(), s(alt));
    map.insert("TITLE".into(), s(title));
    Value::Object(map)
}
