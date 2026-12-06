//! Page data: the template context is built from a database entity.

use axum::http::StatusCode;
use bystrex_core::schema::{IblockHeader, IblockSchema};
use bystrex_core::seo::{SeoData, SeoEntity, SeoTemplate};
use bystrex_core::sites::SiteConfig;
use bystrex_db::elements::ElementRow;
use bystrex_db::memo::{json_weight, Memo};
use bystrex_db::sections::{self, SectionRow};
use bystrex_db::{Db, DbError};
use serde_json::{json, Map, Value as Json};

use crate::render::Body;
use crate::resolve::Target;
use crate::site::{list_url, Site};
use crate::view_list::list_view;
use crate::view_search::search_view;

pub struct RequestInfo {
    pub path: String,
    /// The query string, decoded as a whole.
    pub query: Option<String>,
    /// Query parameters, decoded separately (`+` is a space).
    pub params: Vec<(String, String)>,
    /// The list page number, starting from one.
    pub page: u64,
    /// The request's site: the index in `config.sites`.
    pub site: usize,
    /// The body of a `bx:search.title` suggestion request (POST with `ajax_call=y`).
    pub post: Option<String>,
}

#[derive(Debug, Clone)]
pub struct View {
    pub body: Body,
    pub ctx: Json,
    pub status: StatusCode,
    /// The address for `HX-Push-Url` when the page is served as a fragment.
    pub push_url: Option<String>,
}

pub fn element_json(row: &ElementRow) -> Json {
    json!({
        "id": row.id,
        "iblock_id": row.iblock_id,
        "code": row.code,
        "name": row.name,
        "url": row.url,
        "active_from": row.active_from,
        "active_to": row.active_to,
        "date": row.active_from.as_deref().map(|d| d.get(..10).unwrap_or(d)),
        "preview_text": row.preview_text,
        "detail_text": row.detail_text,
        "props": row.props_map(),
        "section_id": row.section_id,
        "xml_id": row.xml_id,
    })
}

pub fn section_json(row: &SectionRow) -> Json {
    json!({
        "id": row.id,
        "code": row.code,
        "name": row.name,
        "url": row.url,
        "description": row.description,
    })
}

pub(crate) fn crumb(title: &str, url: Option<&str>) -> Json {
    json!({ "title": title, "url": url })
}

/// The request site's settings.
pub(crate) fn current<'a>(site: &'a Site, req: &RequestInfo) -> &'a SiteConfig {
    site.project.config.site_at(req.site)
}

/// `site` in the template context: SITE_ID, SITE_DIR, LANGUAGE_ID and regional settings.
pub(crate) fn site_json(config: &SiteConfig) -> Json {
    json!({
        "id": config.id,
        "name": config.name,
        "base_url": config.base_url,
        "dir": format!("{}/", config.site_dir),
        "lang": config.lang,
        "email": config.email,
        "date_format": config.date_format(),
        "datetime_format": config.datetime_format(),
        "week_start": config.week_start(),
        "dir_rtl": config.rtl,
    })
}

pub(crate) fn base_ctx(site: &Site, req: &RequestInfo) -> Map<String, Json> {
    let mut ctx = Map::new();
    ctx.insert("site".into(), site_json(current(site, req)));
    ctx.insert(
        "request".into(),
        json!({
            "path": req.path,
            "query": req.query,
            "get": query_map(&req.params),
            "post": req.post,
        }),
    );
    // Address folder properties are `GetDirProperty`; a page from `pages/` adds its own.
    let dir_props = bystrex_core::page_dirs::dir_properties(&site.project.sections, &req.path);
    ctx.insert("page_props".into(), json!(dir_props));
    ctx.insert("dir_props".into(), json!(dir_props));
    ctx
}

/// Address parameters for `request.get` (like `$_GET`): a repeated key gives the last
/// value, array keys `a[]` are not included.
fn query_map(params: &[(String, String)]) -> Map<String, Json> {
    let mut out = Map::new();
    for (key, value) in params {
        if !key.is_empty() && !key.contains('[') {
            out.insert(key.clone(), Json::String(value.clone()));
        }
    }
    out
}

pub(crate) fn seo_ctx(
    site: &SiteConfig,
    title: &str,
    description: Option<&str>,
    h1: &str,
    url: Option<&str>,
) -> Json {
    let base = &site.base_url;
    json!({
        "title": title,
        "description": description,
        "h1": h1,
        "canonical": url.map(|u| format!("{base}{u}")),
        "robots": "index, follow",
        "keywords": null,
    })
}

pub(crate) fn seo_template(template: Option<&String>, data: &SeoData<'_>) -> Option<String> {
    let rendered = SeoTemplate::parse(template?).render(data);
    (!rendered.is_empty()).then_some(rendered)
}

/// An infoblock in an SEO template: the preview and detail text are its description.
pub(crate) fn iblock_entity(header: &IblockHeader) -> SeoEntity<'_> {
    let text = header.description.as_deref().unwrap_or("");
    SeoEntity {
        name: &header.name,
        code: &header.code,
        preview_text: text,
        detail_text: text,
    }
}

/// A section in an SEO template: the preview and detail text are its description.
pub(crate) fn section_entity(s: &SectionRow) -> SeoEntity<'_> {
    let text = s.description.as_deref().unwrap_or("");
    SeoEntity {
        name: &s.name,
        code: &s.code,
        preview_text: text,
        detail_text: text,
    }
}

pub fn not_found(site: &Site, req: &RequestInfo) -> View {
    let mut ctx = base_ctx(site, req);
    ctx.insert("breadcrumbs".into(), json!([crumb("Home", Some("/"))]));
    ctx.insert(
        "seo".into(),
        seo_ctx(
            current(site, req),
            "Page not found",
            None,
            "Page not found",
            None,
        ),
    );
    View {
        body: Body::Template("404.html".to_owned()),
        ctx: Json::Object(ctx),
        status: StatusCode::NOT_FOUND,
        push_url: None,
    }
}

/// Page views of a site version by site, list page, address and query
/// (decoded whole and by parameter: two different queries may decode to the
/// same text, and the page number is read from the raw query), see
/// [`bystrex_db::memo`]. Only `GET` views are kept: they depend on nothing
/// else.
pub type Views = Memo<ViewKey, View>;
type ViewKey = (usize, u64, String, Option<String>, Vec<(String, String)>);
/// Memory for kept views, bytes.
pub const VIEWS: u64 = 64 << 20;
/// A request with a longer address is not memoized: no link leads to it.
const VIEW_KEY: usize = 2048;

/// [`build`], or the view kept for the same address.
pub async fn build_cached(
    site: &Site,
    db: &Db,
    target: Target,
    req: &RequestInfo,
) -> Result<View, DbError> {
    let size = req.path.len()
        + req.query.as_ref().map_or(0, String::len)
        + req
            .params
            .iter()
            .map(|(k, v)| k.len() + v.len())
            .sum::<usize>();
    match (&site.views, &req.post) {
        (Some(views), None) if size <= VIEW_KEY => {
            let key = (
                req.site,
                req.page,
                req.path.clone(),
                req.query.clone(),
                req.params.clone(),
            );
            let weigh = |view: &View| json_weight(&view.ctx) + size;
            views.get_or(key, weigh, build(site, db, target, req)).await
        }
        _ => build(site, db, target, req).await,
    }
}

pub async fn build(
    site: &Site,
    db: &Db,
    target: Target,
    req: &RequestInfo,
) -> Result<View, DbError> {
    match target {
        Target::Element(row) => match site.iblock_ids.get(&row.iblock_id) {
            Some(index) => element_view(site, db, *index, row, req).await,
            None => Ok(not_found(site, req)),
        },
        Target::Section(row) => match site.iblock_ids.get(&row.iblock_id) {
            Some(index) => list_view(site, db, *index, Some(row), None, req).await,
            None => Ok(not_found(site, req)),
        },
        Target::List(index) => list_view(site, db, index, None, None, req).await,
        Target::Filter(mut filter) => {
            let section = filter.section.take();
            list_view(site, db, filter.index, section, Some(&filter), req).await
        }
        Target::Search => Ok(search_view(site, req)),
        Target::Page(index) => Ok(crate::view_page::page_view(site, index, req)),
        Target::Redirect { .. } | Target::NotFound => Ok(not_found(site, req)),
    }
}

pub(crate) fn iblock_ctx(site: &Site, index: usize, schema: &IblockSchema) -> (Json, Vec<Json>) {
    let url = list_url(&site.project, index);
    let id = site
        .iblock_ids
        .iter()
        .find_map(|(id, i)| (*i == index).then_some(*id));
    let iblock = json!({ "id": id, "code": schema.code(), "name": schema.header.name, "url": url });
    let crumbs = vec![
        crumb("Home", Some("/")),
        crumb(&schema.header.name, url.as_deref()),
    ];
    (iblock, crumbs)
}

async fn element_view(
    site: &Site,
    db: &Db,
    index: usize,
    row: ElementRow,
    req: &RequestInfo,
) -> Result<View, DbError> {
    let schema = &site.project.iblocks[index];
    let (iblock, mut crumbs) = iblock_ctx(site, index, schema);
    let chain = match row.section_id {
        Some(id) => sections::chain(db, id).await?,
        None => Vec::new(),
    };
    crumbs.extend(chain.iter().map(|s| crumb(&s.name, s.url.as_deref())));
    crumbs.push(crumb(&row.name, None));

    let props = row.props_map();
    let parent = chain.last();
    let data = SeoData {
        this: SeoEntity {
            name: &row.name,
            code: &row.code,
            preview_text: row.preview_text.as_deref().unwrap_or(""),
            detail_text: row.detail_text.as_deref().unwrap_or(""),
        },
        parent: parent.map(section_entity),
        iblock: iblock_entity(&schema.header),
        sections: chain.iter().map(|s| s.name.as_str()).collect(),
        props: Some(&props),
    };
    // Values computed at import win over the template: the address and meta must not drift.
    let title = row
        .seo_title
        .clone()
        .or_else(|| seo_template(schema.header.seo_element_title.as_ref(), &data))
        .unwrap_or_else(|| row.name.clone());
    let description = row
        .seo_description
        .clone()
        .or_else(|| seo_template(schema.header.seo_element_description.as_ref(), &data))
        .or_else(|| row.preview_text.clone());
    let h1 = row.seo_h1.clone().unwrap_or_else(|| row.name.clone());

    let mut ctx = base_ctx(site, req);
    ctx.insert("iblock".into(), iblock);
    ctx.insert("element".into(), element_json(&row));
    ctx.insert("section".into(), parent.map_or(Json::Null, section_json));
    ctx.insert("breadcrumbs".into(), Json::Array(crumbs));
    let mut seo = seo_ctx(
        current(site, req),
        &title,
        description.as_deref(),
        &h1,
        row.url.as_deref(),
    );
    if let Some(keywords) = row.seo_keywords.as_deref() {
        seo["keywords"] = json!(keywords);
    }
    ctx.insert("seo".into(), seo);
    Ok(View {
        body: Body::Template(schema.template_element()),
        ctx: Json::Object(ctx),
        status: StatusCode::OK,
        push_url: None,
    })
}
