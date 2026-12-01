//! A static page from `pages/`: properties inherited from `_section.toml`
//! sections, SEO from them and the navigation chain by section names
//! (`bystrex_core::page_dirs`).

use std::collections::BTreeMap;

use axum::http::StatusCode;
use bystrex_core::page_dirs::{self, Sections};
use bystrex_core::pages::Page;
use serde_json::{json, Value as Json};

use crate::render::Body;
use crate::site::Site;
use crate::view::{base_ctx, crumb, current, seo_ctx, RequestInfo, View};

/// Page properties: its own win over section properties.
pub(crate) fn page_properties(sections: &Sections, page: &Page) -> BTreeMap<String, String> {
    let mut props = page_dirs::dir_properties(sections, &page.url);
    if let Some(description) = &page.description {
        props.insert("description".into(), description.clone());
    }
    props.extend(page.properties.clone());
    props
}

/// The chain: section names from the root; without a root name, "Home"; a page
/// without its own section comes as the last item. `not_show_nav_chain = "Y"` gives empty.
fn breadcrumbs(
    sections: &Sections,
    page: &Page,
    title: &str,
    props: &BTreeMap<String, String>,
) -> Vec<Json> {
    if props.get("not_show_nav_chain").is_some_and(|v| v == "Y") {
        return Vec::new();
    }
    let chain = page_dirs::chain(sections, &page.url);
    let mut crumbs = Vec::new();
    if chain.first().is_none_or(|(_, url)| url != "/") {
        crumbs.push(crumb("Home", Some("/")));
    }
    for (name, url) in &chain {
        // The page's own section is text; `link` is the address for the Bitrix chain's
        // `arResult`, where every section has a link.
        let mut item = crumb(name, (*url != page.url).then_some(url.as_str()));
        item["link"] = Json::String(url.clone());
        crumbs.push(item);
    }
    let own = chain.last().is_some_and(|(_, url)| *url == page.url);
    if page.url != "/" && !own {
        // Bystrex's own item: page items (`bx_chain_add`) replace it.
        let mut last = crumb(title, None);
        last["auto"] = Json::Bool(true);
        crumbs.push(last);
    }
    crumbs
}

pub fn page_view(site: &Site, index: usize, req: &RequestInfo) -> View {
    let project = &site.project;
    let Some(page) = project.pages.get(index) else {
        return View {
            body: Body::Page(index),
            ctx: Json::Object(base_ctx(site, req)),
            status: StatusCode::NOT_FOUND,
            push_url: None,
        };
    };
    let title = page
        .title
        .clone()
        .unwrap_or_else(|| current(site, req).name.clone());
    let props = page_properties(&project.sections, page);
    let mut ctx = base_ctx(site, req);
    ctx.insert(
        "page".into(),
        json!({ "url": page.url, "title": page.title, "file": page.file, "props": props }),
    );
    ctx.insert(
        "breadcrumbs".into(),
        Json::Array(breadcrumbs(&project.sections, page, &title, &props)),
    );
    // A page with a complex component is responsible for its folder: every
    // folder address has its own canonical address.
    let url = match site.folder_page(&req.path) {
        Some(owner) if owner == index => req.path.as_str(),
        _ => page.url.as_str(),
    };
    let mut seo = seo_ctx(
        current(site, req),
        &title,
        props.get("description").map(String::as_str),
        &title,
        Some(url),
    );
    if let Json::Object(seo) = &mut seo {
        for key in ["robots", "keywords"] {
            if let Some(value) = props.get(key) {
                seo.insert(key.into(), json!(value));
            }
        }
    }
    ctx.insert("seo".into(), seo);
    ctx.insert("page_props".into(), json!(props));
    View {
        body: Body::Page(index),
        ctx: Json::Object(ctx),
        status: StatusCode::OK,
        push_url: None,
    }
}
