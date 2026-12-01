//! `bx:search.page` results: a `SEARCH` item from
//! a found document and the `TAGS_CHAIN` chain of selected tags.

use bystrex_core::compat::dates::DateTime;
use bystrex_core::compat::text::{escape_ex, escape_std};
use bystrex_core::Project;
use bystrex_search::{DocKind, Hit};
use serde_json::{json, Map, Value};

use super::search_params::Iblock;
use super::search_url::{cur_page_param, urlencode};

/// What tag search links need.
pub struct TagLinks<'a> {
    /// The search page path.
    pub path: &'a str,
    /// Other request parameters without `tags`.
    pub rest: &'a str,
    /// Request tags (`~TAGS_ARRAY`).
    pub selected: &'a [String],
    /// `TAGS_INHERIT=Y`: a tag link adds it to the selected ones.
    pub inherit: bool,
}

impl TagLinks<'_> {
    fn url(&self, tags: &[&str]) -> String {
        cur_page_param(
            self.path,
            self.rest,
            &format!("tags={}", urlencode(&tags.join(","))),
        )
    }
}

/// A string and its escaped pair, as in `GetNext`.
fn put(item: &mut Map<String, Value>, key: &str, raw: &str) {
    item.insert(key.to_owned(), json!(escape_ex(raw)));
    item.insert(format!("~{key}"), json!(raw));
}

/// Formatted fields are already HTML: both pairs are the same.
fn put_html(item: &mut Map<String, Value>, key: &str, html: &str) {
    item.insert(key.to_owned(), json!(html));
    item.insert(format!("~{key}"), json!(html));
    item.insert(format!("{key}_TYPE"), json!("html"));
    item.insert(format!("~{key}_TYPE"), json!("html"));
}

/// The section chain up to the address: links joined with `&nbsp;/&nbsp;`.
fn chain_path(project: &Project, url: &str) -> String {
    bystrex_core::page_dirs::chain(&project.sections, url)
        .iter()
        .map(|(name, folder)| {
            format!(
                "<a href=\"{}\">{}</a>",
                escape_std(folder),
                escape_std(name)
            )
        })
        .collect::<Vec<_>>()
        .join("&nbsp;/&nbsp;")
}

/// A `SEARCH` item from a found document.
pub fn item(project: &Project, iblocks: &[Iblock], hit: &Hit, links: &TagLinks<'_>) -> Value {
    let site = &project.config.site().id;
    let mut item = Map::new();
    let (module, item_id, param1, param2) = match hit.kind {
        DocKind::Page => (
            "main",
            format!("{site}|{}", hit.url),
            String::new(),
            String::new(),
        ),
        _ => {
            let iblock = iblocks.iter().find(|i| i.code == hit.iblock);
            (
                "iblock",
                hit.id.to_string(),
                iblock.map(|i| i.type_id.clone()).unwrap_or_default(),
                iblock.map(|i| i.id.to_string()).unwrap_or_default(),
            )
        }
    };
    put(&mut item, "ID", &hit.id.to_string());
    put(&mut item, "MODULE_ID", module);
    put(&mut item, "ITEM_ID", &item_id);
    put(&mut item, "PARAM1", &param1);
    put(&mut item, "PARAM2", &param2);
    put(&mut item, "SITE_ID", site);
    put(&mut item, "TITLE", &hit.title);
    put_html(&mut item, "TITLE_FORMATED", &hit.title_html);
    // A snippet from text without markup: spaces and line breaks collapse to one space.
    let body = hit.snippet.split_whitespace().collect::<Vec<_>>().join(" ");
    put_html(&mut item, "BODY_FORMATED", &body);
    // The address is escaped twice, as in the component: `GetNext` and once more for HTML.
    item.insert("URL".into(), json!(escape_std(&escape_ex(&hit.url))));
    item.insert("~URL".into(), json!(hit.url));
    let plain = hit.url.split(['?', '#']).next().unwrap_or_default();
    put(&mut item, "URL_WO_PARAMS", plain);
    let offset = i64::from(project.config.site().utc_offset());
    let (short, full) = match hit.changed {
        0 => (String::new(), String::new()),
        t => {
            let local = DateTime::from_unix(t + offset);
            (local.format("d.m.Y"), local.full())
        }
    };
    put(&mut item, "DATE_CHANGE", &short);
    put(&mut item, "FULL_DATE_CHANGE", &full);
    let chain = chain_path(project, plain);
    item.insert("CHAIN_PATH".into(), json!(chain));
    item.insert("~CHAIN_PATH".into(), json!(chain));
    item.insert("~TAGS".into(), json!(hit.tags.join(", ")));
    let tags: Vec<Value> = hit
        .tags
        .iter()
        .map(|tag| {
            let mut chosen: Vec<&str> = if links.inherit {
                links.selected.iter().map(String::as_str).collect()
            } else {
                Vec::new()
            };
            if !chosen.contains(&tag.as_str()) {
                chosen.push(tag);
            }
            json!({ "URL": links.url(&chosen), "TAG_NAME": escape_ex(tag) })
        })
        .collect();
    item.insert("TAGS".into(), Value::Array(tags));
    Value::Object(item)
}

/// `TAGS_CHAIN`: for each selected tag, a search up to and including it and
/// one without it. The name is escaped: the template outputs it as is.
pub fn tags_chain(links: &TagLinks<'_>) -> Value {
    let all: Vec<&str> = links.selected.iter().map(String::as_str).collect();
    let chain = all
        .iter()
        .enumerate()
        .map(|(i, tag)| {
            let without: Vec<&str> = all.iter().filter(|t| *t != tag).copied().collect();
            json!({
                "TAG_NAME": escape_ex(tag),
                "TAG_PATH": links.url(&all[..=i]),
                "TAG_WITHOUT": links.url(&without),
            })
        })
        .collect();
    Value::Array(chain)
}
