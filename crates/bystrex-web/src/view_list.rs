//! An infoblock list and section, with the smart filter if the infoblock has one.

use axum::http::StatusCode;
use bystrex_core::filter::{format_num, FilterSpec, Selection, PARAM_PREFIX};
use bystrex_core::schema::IblockSchema;
use bystrex_core::seo::SeoData;
use bystrex_db::elements::{self, ElementRow};
use bystrex_db::sections::{self, SectionRow};
use bystrex_db::{Db, DbError};
use bystrex_search::{Facet, ListQuery};
use serde_json::{json, Map, Value as Json};

use crate::facet_names::{label, Names};
use crate::render::Body;
use crate::resolve::FilterTarget;
use crate::site::{list_url, Site};
use crate::view::{
    base_ctx, crumb, current, element_json, iblock_ctx, iblock_entity, not_found, section_entity,
    section_json, seo_ctx, seo_template, RequestInfo, View,
};

/// A list page: elements, total, facets (empty without an index).
struct Page {
    rows: Vec<ElementRow>,
    total: u64,
    page: u64,
    pages: u64,
    facets: Vec<Facet>,
    /// Reference table value labels.
    names: Names,
}

async fn from_db(
    db: &Db,
    iblock_id: i64,
    section_id: Option<i64>,
    size: u32,
    page: u64,
) -> Result<Page, DbError> {
    let total = elements::count(db, iblock_id, section_id).await?;
    let pages = total.div_ceil(u64::from(size)).max(1);
    let page = page.clamp(1, pages);
    let offset = (page - 1) * u64::from(size);
    let rows = elements::list(db, iblock_id, section_id, size, offset).await?;
    Ok(Page {
        rows,
        total,
        page,
        pages,
        facets: Vec::new(),
        names: Names::new(),
    })
}

/// A selection through the search index; `None` means the index is unavailable or returned an error.
async fn from_index(
    site: &Site,
    db: &Db,
    schema: &IblockSchema,
    section_id: Option<i64>,
    spec: &FilterSpec,
    size: u32,
    page: u64,
) -> Result<Option<Page>, DbError> {
    let Some(index) = &site.search else {
        return Ok(None);
    };
    let run = |page: u64| {
        let offset = usize::try_from((page.max(1) - 1) * u64::from(size)).unwrap_or(usize::MAX);
        index.list(&ListQuery {
            schema,
            section: section_id,
            filter: spec,
            offset,
            limit: size as usize,
            now: bystrex_search::now(),
        })
    };
    let mut result = run(page);
    if let Ok(r) = &result {
        let pages = r.total.div_ceil(u64::from(size)).max(1);
        if page > pages {
            result = run(pages);
        }
    }
    let result = match result {
        Ok(result) => result,
        Err(error) => {
            tracing::warn!(%error, iblock = schema.code(), "filter unavailable, list from the database");
            return Ok(None);
        }
    };
    let pages = result.total.div_ceil(u64::from(size)).max(1);
    let names = crate::facet_names::load(db, schema, &result.facets).await?;
    Ok(Some(Page {
        rows: elements::by_ids(db, &result.ids).await?,
        total: result.total,
        page: page.clamp(1, pages),
        pages,
        facets: result.facets,
        names,
    }))
}

pub(crate) async fn list_view(
    site: &Site,
    db: &Db,
    index: usize,
    section: Option<SectionRow>,
    filter: Option<&FilterTarget>,
    req: &RequestInfo,
) -> Result<View, DbError> {
    let schema = &site.project.iblocks[index];
    let Some(iblock_id) = site
        .iblock_ids
        .iter()
        .find_map(|(id, i)| (*i == index).then_some(*id))
    else {
        return Ok(not_found(site, req));
    };
    let (iblock, mut crumbs) = iblock_ctx(site, index, schema);
    let section_id = section.as_ref().map(|s| s.id);
    let chain = match section_id {
        Some(id) => sections::chain(db, id).await?,
        None => Vec::new(),
    };
    crumbs.extend(chain.iter().map(|s| crumb(&s.name, s.url.as_deref())));

    let empty = FilterSpec::default();
    let spec = filter.map_or(&empty, |f| &f.spec);
    let size = schema.page_size();
    let indexed = if schema.has_filter() {
        from_index(site, db, schema, section_id, spec, size, req.page).await?
    } else {
        None
    };
    let list = match indexed {
        Some(list) => list,
        None => from_db(db, iblock_id, section_id, size, req.page).await?,
    };
    let children = sections::children(db, iblock_id, section_id).await?;

    let own_url = match &section {
        Some(s) => s.url.clone(),
        None => list_url(&site.project, index),
    };
    let base = own_url.unwrap_or_else(|| req.path.clone());
    let canonical = filter.map_or_else(|| base.clone(), |f| f.canonical.clone());
    let page_url = |n: u64| {
        if n <= 1 {
            canonical.clone()
        } else {
            format!("{canonical}?page={n}")
        }
    };

    let (mut title, mut description, mut h1) = names(schema, section.as_ref(), &chain);
    let landing = (!spec.is_empty())
        .then(|| schema.landing(&canonical))
        .flatten();
    let mut robots = "index, follow";
    if !spec.is_empty() {
        let labels = selection_labels(schema, spec, &list.facets, &list.names);
        title = format!("{title}: {labels}");
        h1 = format!("{h1}: {labels}");
        robots = "noindex, follow";
    }
    if let Some(landing) = landing {
        title = landing.title.clone().unwrap_or(title);
        h1 = landing.h1.clone().unwrap_or(h1);
        description = landing.description.clone().or(description);
        robots = if landing.index {
            "index, follow"
        } else {
            "noindex, follow"
        };
    }

    let mut ctx = base_ctx(site, req);
    ctx.insert("iblock".into(), iblock);
    ctx.insert(
        "section".into(),
        section.as_ref().map_or(Json::Null, section_json),
    );
    ctx.insert(
        "sections".into(),
        children.iter().map(section_json).collect(),
    );
    ctx.insert(
        "elements".into(),
        list.rows.iter().map(element_json).collect(),
    );
    let page = list.page;
    ctx.insert(
        "pagination".into(),
        json!({
            "page": page,
            "pages": list.pages,
            "total": list.total,
            "prev_url": (page > 1).then(|| page_url(page - 1)),
            "next_url": (page < list.pages).then(|| page_url(page + 1)),
        }),
    );
    ctx.insert(
        "filter".into(),
        if schema.has_filter() {
            filter_ctx(schema, spec, &base, &canonical, &list, landing)
        } else {
            Json::Null
        },
    );
    ctx.insert("breadcrumbs".into(), Json::Array(crumbs));
    let mut seo = seo_ctx(
        current(site, req),
        &title,
        description.as_deref(),
        &h1,
        Some(&page_url(page)),
    );
    seo["robots"] = json!(robots);
    if let Some(keywords) = section.as_ref().and_then(|s| s.seo_keywords.as_deref()) {
        seo["keywords"] = json!(keywords);
    }
    ctx.insert("seo".into(), seo);
    Ok(View {
        body: Body::Template(schema.template_list()),
        ctx: Json::Object(ctx),
        status: StatusCode::OK,
        push_url: Some(page_url(page)),
    })
}

/// The title, description and `h1` of a list or section without a filter.
fn names(
    schema: &IblockSchema,
    section: Option<&SectionRow>,
    chain: &[SectionRow],
) -> (String, Option<String>, String) {
    let Some(s) = section else {
        return (schema.header.name.clone(), None, schema.header.name.clone());
    };
    let parent = chain.len().checked_sub(2).and_then(|i| chain.get(i));
    let data = SeoData {
        this: section_entity(s),
        // A root section's parent is the infoblock.
        parent: Some(parent.map_or_else(|| iblock_entity(&schema.header), section_entity)),
        iblock: iblock_entity(&schema.header),
        sections: chain[..chain.len().saturating_sub(1)]
            .iter()
            .map(|p| p.name.as_str())
            .collect(),
        props: None,
    };
    let title = s
        .seo_title
        .clone()
        .or_else(|| seo_template(schema.header.seo_section_title.as_ref(), &data))
        .unwrap_or_else(|| s.name.clone());
    let description = s
        .seo_description
        .clone()
        .or_else(|| seo_template(schema.header.seo_section_description.as_ref(), &data));
    (
        title,
        description,
        s.seo_h1.clone().unwrap_or_else(|| s.name.clone()),
    )
}

/// Selection labels for the title: "Moscow, Kazan, Salary from 90000 to 200000".
fn selection_labels(
    schema: &IblockSchema,
    spec: &FilterSpec,
    facets: &[Facet],
    names: &Names,
) -> String {
    let mut parts = Vec::new();
    for property in &schema.properties {
        let facet = facets.iter().find(|f| f.code == property.code);
        match spec.items.get(&property.code) {
            Some(Selection::Values(keys)) => {
                for key in keys {
                    let label = facet
                        .and_then(|f| f.values.iter().find(|v| &v.key == key))
                        .map_or(key.as_str(), |v| label(names, &property.code, v));
                    parts.push(label.to_owned());
                }
            }
            Some(Selection::Range { from, to }) => {
                let mut text = property.name.clone();
                if let Some(from) = from {
                    text.push_str(&format!(" from {}", format_num(*from)));
                }
                if let Some(to) = to {
                    text.push_str(&format!(" to {}", format_num(*to)));
                }
                parts.push(text);
            }
            None => {}
        }
    }
    parts.join(", ")
}

fn filter_ctx(
    schema: &IblockSchema,
    spec: &FilterSpec,
    base: &str,
    canonical: &str,
    list: &Page,
    landing: Option<&bystrex_core::schema::Landing>,
) -> Json {
    let (facets, names) = (&list.facets, &list.names);
    // Value labels, for links in the Bitrix format.
    let known = |code: &str| -> Vec<(String, String)> {
        facets
            .iter()
            .filter(|f| f.code == code)
            .flat_map(|f| f.values.iter().map(|v| (v.key.clone(), v.label.clone())))
            .collect()
    };
    let facets: Vec<Json> = facets
        .iter()
        .map(|facet| {
            let mut out = match serde_json::to_value(facet) {
                Ok(Json::Object(map)) => map,
                _ => Map::new(),
            };
            for (key, value) in [
                ("min", facet.min),
                ("max", facet.max),
                ("from", facet.from),
                ("to", facet.to),
                ("filtered_min", facet.filtered_min),
                ("filtered_max", facet.filtered_max),
            ] {
                out.insert(key.into(), number(value));
            }
            out.insert(
                "param".into(),
                json!(format!("{PARAM_PREFIX}{}", facet.code.to_lowercase())),
            );
            let values: Vec<Json> = facet
                .values
                .iter()
                .map(|v| {
                    json!({
                        "key": v.key,
                        "label": label(names, &facet.code, v),
                        "count": v.count,
                        "selected": v.selected,
                        "disabled": v.disabled,
                        "url": spec.toggled(&facet.code, &v.key).url(base, schema, known),
                    })
                })
                .collect();
            out.insert("values".into(), Json::Array(values));
            Json::Object(out)
        })
        .collect();
    json!({
        "action": base,
        "url": canonical,
        "active": !spec.is_empty(),
        "clear_url": base,
        "facets": facets,
        "landing": landing.map(|l| json!({ "url": l.url, "text": l.text })),
    })
}

/// Integers without `.0`: easier to put into form fields that way.
fn number(value: Option<f64>) -> Json {
    match value {
        Some(v) if v.fract() == 0.0 && v.abs() < 9.0e15 => json!(v as i64),
        Some(v) => json!(v),
        None => Json::Null,
    }
}
