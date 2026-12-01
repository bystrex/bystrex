//! Sample data for the `bystrex check` trial render: built from the schema,
//! so the check does not depend on the database contents.

use bystrex_core::filter::{facet_kind, FacetKind, PARAM_PREFIX};
use bystrex_core::schema::{IblockSchema, PropertySchema, PropertyType};
use bystrex_core::Project;
use serde_json::{json, Map, Value as Json};

use crate::blocks::DataSource;
use crate::site::list_url;

pub struct SampleSource {
    pub iblocks: Vec<IblockSchema>,
    /// The project root: whether there is an own component (`local/components/…/component.js`).
    pub root: std::path::PathBuf,
}

impl SampleSource {
    fn schema(&self, code: &str) -> Option<&IblockSchema> {
        self.iblocks.iter().find(|i| i.code() == code)
    }
}

impl DataSource for SampleSource {
    fn elements(&self, iblock: &str, _limit: u32) -> Result<Vec<Json>, String> {
        Ok(self
            .schema(iblock)
            .map(|s| vec![element(s, 1), element(s, 2)])
            .unwrap_or_default())
    }

    fn sections(&self, _iblock: &str) -> Result<Vec<Json>, String> {
        Ok(vec![section()])
    }

    /// The component is not run: loading in the sandbox checks it, and the shape of
    /// `arResult` is not known in advance. `null` means "exists, no data".
    fn own_component(&self, name: &str, _params: &Json) -> Option<Result<Json, String>> {
        use bystrex_core::layout::{own_component, own_component_dir, COMPONENT_FILE};
        let (ns, local) = own_component(name)?;
        let file = self
            .root
            .join(own_component_dir(ns, local))
            .join(COMPONENT_FILE);
        file.is_file().then_some(Ok(Json::Null))
    }

    /// The handler is not run: the keys it adds are not known in advance.
    fn modify(&self, folder: &str, result: Json, _params: &Json) -> Result<Option<Json>, String> {
        let file = self
            .root
            .join(folder)
            .join(bystrex_core::layout::RESULT_MODIFIER);
        Ok((!file.is_file()).then_some(result))
    }
}

fn property_value(property: &PropertySchema) -> Json {
    let one = match property.kind {
        PropertyType::String | PropertyType::Text | PropertyType::Reference => json!("Example"),
        PropertyType::Html => json!("<p>Sample</p>"),
        PropertyType::Number | PropertyType::Element | PropertyType::Section => json!(1),
        PropertyType::Bool => json!(true),
        PropertyType::Date => json!("2026-01-15"),
        PropertyType::Enum => json!(property.values.first().map_or("value", String::as_str)),
        PropertyType::File => json!("/upload/sample.jpg"),
    };
    if property.multiple {
        json!([one])
    } else {
        one
    }
}

pub fn element(schema: &IblockSchema, n: i64) -> Json {
    let props: Map<String, Json> = schema
        .properties
        .iter()
        .map(|p| (p.code.clone(), property_value(p)))
        .collect();
    json!({
        "id": n,
        "code": format!("primer-{n}"),
        "name": format!("Sample element {n}"),
        "url": format!("/{}/primer-{n}/", schema.code()),
        "active_from": "2026-01-15T10:00:00",
        "active_to": null,
        "date": "2026-01-15",
        "preview_text": "Short description.",
        "detail_text": "<p>Full description.</p>",
        "props": props,
        "section_id": 1,
        "xml_id": format!("primer-{n}"),
    })
}

pub fn section() -> Json {
    json!({
        "id": 1,
        "code": "razdel",
        "name": "Sample section",
        "url": "/razdel/",
        "description": "Section description.",
    })
}

fn base(project: &Project, path: &str, title: &str) -> Map<String, Json> {
    let mut ctx = Map::new();
    ctx.insert("site".into(), crate::view::site_json(project.config.site()));
    ctx.insert(
        "request".into(),
        json!({ "path": path, "query": null, "get": {} }),
    );
    ctx.insert(
        "breadcrumbs".into(),
        json!([{ "title": "Home", "url": "/" }, { "title": title, "url": null }]),
    );
    ctx.insert(
        "seo".into(),
        json!({
            "title": title,
            "description": "Page description.",
            "h1": title,
            "canonical": format!("{}{path}", project.config.site().base_url),
            "robots": "index, follow",
            "keywords": null,
        }),
    );
    let dir_props = bystrex_core::page_dirs::dir_properties(&project.sections, path);
    ctx.insert("page_props".into(), json!(dir_props));
    ctx.insert("dir_props".into(), json!(dir_props));
    ctx
}

fn iblock(project: &Project, index: usize) -> Json {
    let schema = &project.iblocks[index];
    json!({
        "code": schema.code(),
        "name": schema.header.name,
        "url": list_url(project, index),
    })
}

/// The context of an infoblock list (`with_section = false`) or section.
pub fn list_ctx(project: &Project, index: usize, with_section: bool) -> Json {
    let schema = &project.iblocks[index];
    let mut ctx = base(project, "/primer/", &schema.header.name);
    ctx.insert("iblock".into(), iblock(project, index));
    ctx.insert(
        "section".into(),
        if with_section { section() } else { Json::Null },
    );
    ctx.insert("sections".into(), json!([section()]));
    ctx.insert(
        "elements".into(),
        json!([element(schema, 1), element(schema, 2)]),
    );
    ctx.insert(
        "pagination".into(),
        json!({
            "page": 2, "pages": 3, "total": 50,
            "prev_url": "/primer/", "next_url": "/primer/?page=3",
        }),
    );
    ctx.insert("filter".into(), filter(schema));
    Json::Object(ctx)
}

/// A smart filter sample: one facet for each property with `filterable = true`.
fn filter(schema: &IblockSchema) -> Json {
    if !schema.has_filter() {
        return Json::Null;
    }
    let facets: Vec<Json> = schema
        .properties
        .iter()
        .filter(|p| p.filterable)
        .filter_map(|p| {
            let kind = facet_kind(p)?;
            let code = p.code.to_lowercase();
            let values = match kind {
                FacetKind::Values => json!([{
                    "key": "primer", "label": "Example", "count": 2, "selected": true, "disabled": false,
                    "url": "/primer/",
                }, {
                    "key": "drugoe", "label": "Other", "count": 0, "selected": false, "disabled": true,
                    "url": format!("/primer/f/{code}-drugoe,primer/"),
                }]),
                FacetKind::Range => json!([]),
            };
            let range = kind == FacetKind::Range;
            Some(json!({
                "code": p.code, "name": p.name,
                "type": if range { "range" } else { "values" },
                "param": format!("{PARAM_PREFIX}{code}"),
                "values": values,
                "min": range.then_some(1), "max": range.then_some(100),
                "from": range.then_some(10), "to": null,
                "filtered_min": range.then_some(10), "filtered_max": range.then_some(90),
            }))
        })
        .collect();
    json!({
        "action": "/primer/",
        "url": "/primer/f/primer/",
        "active": true,
        "clear_url": "/primer/",
        "facets": facets,
        "landing": { "url": "/primer/f/primer/", "text": "<p>Landing page text.</p>" },
    })
}

/// The search page context.
pub fn search_ctx(project: &Project) -> Json {
    let url = project.config.search.url.clone().unwrap_or_default();
    let mut ctx = base(project, &url, "Search: example");
    ctx.insert(
        "search".into(),
        json!({
            "url": url, "query": "example", "total": 1,
            "hits": [{
                "kind": "page", "iblock": "", "id": 0, "title": "Example",
                "url": "/primer/", "snippet": "Text with the found word <b>example</b>.",
            }],
            "error": null, "typed": "ghbvth",
            "typed_url": format!("{url}?q=ghbvth&spell=1"), "how": "r",
            "by_relevance_url": format!("{url}?q=primer"),
            "by_date_url": format!("{url}?q=primer&how=d"),
        }),
    );
    ctx.insert(
        "pagination".into(),
        json!({ "page": 1, "pages": 1, "total": 1, "prev_url": null, "next_url": null }),
    );
    Json::Object(ctx)
}

/// The search suggestion context.
pub fn suggest_ctx(project: &Project) -> Json {
    let url = project.config.search.url.clone().unwrap_or_default();
    let mut ctx = base(project, &url, "Search");
    ctx.insert(
        "suggest".into(),
        json!({
            "query": "ex", "input_id": "title-search-input",
            "items": [{
                "kind": "page", "iblock": "", "id": 0, "title": "Example",
                "title_html": "<b>Ex</b>ample", "url": "/primer/",
            }],
            "all_url": format!("{url}?q=%D0%BF%D1%80%D0%B8"),
        }),
    );
    Json::Object(ctx)
}

pub fn element_ctx(project: &Project, index: usize) -> Json {
    let schema = &project.iblocks[index];
    let mut ctx = base(project, "/primer/primer-1/", "Sample element 1");
    ctx.insert("iblock".into(), iblock(project, index));
    ctx.insert("element".into(), element(schema, 1));
    ctx.insert("section".into(), section());
    Json::Object(ctx)
}

pub fn page_ctx(project: &Project, index: usize) -> Json {
    let page = &project.pages[index];
    let title = page.title.as_deref().unwrap_or("Page");
    let mut ctx = base(project, &page.url, title);
    let props = crate::view_page::page_properties(&project.sections, page);
    ctx.insert(
        "page".into(),
        json!({ "url": page.url, "title": page.title, "file": page.file, "props": props }),
    );
    ctx.insert("page_props".into(), json!(props));
    Json::Object(ctx)
}

pub fn not_found_ctx(project: &Project) -> Json {
    Json::Object(base(project, "/net-takoy-stranicy/", "Page not found"))
}
