//! The infoblock in `arResult`: the top level of `news.list` and `IBLOCK` of
//! `news.detail`. Settings Bystrex does not have take the previous system's defaults.

use bystrex_core::config::SiteConfig;
use bystrex_core::schema::IblockSchema;
use bystrex_core::Project;
use bystrex_db::getlist::template_row;
use serde_json::{json, Map, Value};

use crate::site::list_url;

/// The site host name from the base address: `https://example.com` → `example.com`.
fn server_name(base_url: &str) -> &str {
    let host = base_url
        .split_once("://")
        .map_or(base_url, |(_, rest)| rest);
    host.split(['/', ':']).next().unwrap_or_default()
}

/// Address fields the selection adds to the infoblock record.
#[derive(Clone, Default)]
pub struct Addr {
    pub type_id: String,
    pub code: String,
    pub xml_id: Option<String>,
    pub lid: String,
    pub lang_dir: String,
    pub server_name: String,
}

fn site<'p>(project: &'p Project, schema: &IblockSchema) -> &'p SiteConfig {
    let config = &project.config;
    schema
        .header
        .sites
        .first()
        .and_then(|id| config.site_by_id(id))
        .unwrap_or_else(|| config.site())
}

/// The site folder in the previous system's form: the root is `/`, otherwise `/dir/`.
fn lang_dir(site_dir: &str) -> String {
    let dir = site_dir.trim_matches('/');
    if dir.is_empty() {
        "/".into()
    } else {
        format!("/{dir}/")
    }
}

/// Infoblock address fields.
pub fn addr(project: &Project, schema: &IblockSchema) -> Addr {
    let h = &schema.header;
    let site = site(project, schema);
    Addr {
        type_id: h.type_id.clone().unwrap_or_else(|| h.code.clone()),
        code: h.code.clone(),
        xml_id: h.xml_id.clone(),
        lid: site.id.clone(),
        lang_dir: lang_dir(&site.site_dir),
        server_name: server_name(&site.base_url).to_owned(),
    }
}

/// The infoblock row "for the template" with `~` pairs.
pub fn row(project: &Project, index: usize, schema: &IblockSchema, id: i64) -> Map<String, Value> {
    let h = &schema.header;
    let site = site(project, schema);
    let mask = |m: &Option<String>| m.clone().unwrap_or_default();
    let raw = json!({
        "ID": id.to_string(),
        "TIMESTAMP_X": null,
        "IBLOCK_TYPE_ID": h.type_id.clone().unwrap_or_else(|| h.code.clone()),
        "LID": site.id,
        "CODE": h.code,
        "API_CODE": null,
        "NAME": h.name,
        "ACTIVE": "Y",
        "SORT": "500",
        "LIST_PAGE_URL": list_url(project, index).unwrap_or_default(),
        "DETAIL_PAGE_URL": mask(&h.url_element),
        "SECTION_PAGE_URL": mask(&h.url_section),
        "CANONICAL_PAGE_URL": "",
        "PICTURE": null,
        "DESCRIPTION": h.description.clone().unwrap_or_default(),
        "DESCRIPTION_TYPE": "text",
        "XML_ID": h.xml_id,
        "INDEX_ELEMENT": "Y",
        "INDEX_SECTION": "N",
        "WORKFLOW": "N",
        "BIZPROC": "N",
        "SECTION_CHOOSER": "L",
        "LIST_MODE": "",
        "RIGHTS_MODE": "S",
        "SECTION_PROPERTY": "N",
        "PROPERTY_INDEX": "N",
        "VERSION": "1",
        "SECTIONS_NAME": "Разделы",
        "SECTION_NAME": "Раздел",
        "ELEMENTS_NAME": "Элементы",
        "ELEMENT_NAME": "Элемент",
        "EXTERNAL_ID": h.xml_id,
        "LANG_DIR": lang_dir(&site.site_dir),
        "SERVER_NAME": server_name(&site.base_url),
    });
    match raw {
        Value::Object(map) => template_row(map),
        _ => Map::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::{lang_dir, server_name};

    #[test]
    fn host_from_base_url() {
        assert_eq!(server_name("https://example.ru"), "example.ru");
        assert_eq!(server_name("http://localhost:8080/"), "localhost");
        assert_eq!(server_name(""), "");
    }

    #[test]
    fn site_folder() {
        assert_eq!(lang_dir(""), "/");
        assert_eq!(lang_dir("/en"), "/en/");
    }
}
