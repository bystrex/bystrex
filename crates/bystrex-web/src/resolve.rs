//! Storefront routing: redirects → complex component folders → legacy
//! addresses → SEF masks → pages → 404.

use std::collections::BTreeMap;

use bystrex_core::filter::{split_path, value_keys, FilterSpec, LegacyFilter};
use bystrex_core::schema::{FilterUrls, IblockSchema};
use bystrex_db::elements::{self, ElementRow};
use bystrex_db::memo::Memo;
use bystrex_db::paths::{self, KIND_ELEMENT, KIND_SECTION};
use bystrex_db::sections::{self, SectionRow};
use bystrex_db::{Db, DbError};
use bystrex_search::ListQuery;

use crate::site::{list_url, Site};

#[derive(Debug, Clone)]
pub enum Target {
    Redirect {
        to: String,
        code: u16,
    },
    Element(ElementRow),
    Section(SectionRow),
    /// An infoblock list; the index in `project.iblocks`.
    List(usize),
    /// A page from `pages/`; the index in `project.pages`.
    Page(usize),
    /// A list or section with a smart filter selection.
    Filter(Box<FilterTarget>),
    /// The site search page.
    Search,
    NotFound,
}

#[derive(Debug, Clone)]
pub struct FilterTarget {
    /// The infoblock index in `project.iblocks`.
    pub index: usize,
    pub section: Option<SectionRow>,
    pub spec: FilterSpec,
    /// The list or section address the filter addresses are built from.
    pub base: String,
    /// The canonical selection address.
    pub canonical: String,
    /// The selection came as form parameters (`?f.city=…`), not as an address.
    pub from_query: bool,
}

/// Resolved addresses of a site version, see [`bystrex_db::memo`].
pub type Routes = Memo<(String, Option<String>), Target>;
/// Memory for kept addresses, bytes.
pub const ROUTES: u64 = 8 << 20;
/// A longer address is resolved every time: it is not one a link leads to.
const ROUTE_KEY: usize = 512;

/// `path` is the decoded request path, `query` the query string without `?`.
pub async fn resolve(
    site: &Site,
    db: &Db,
    path: &str,
    query: Option<&str>,
) -> Result<Target, DbError> {
    let len = path.len() + query.map_or(0, str::len);
    match &site.routes {
        Some(routes) if len <= ROUTE_KEY => {
            let key = (path.to_owned(), query.map(str::to_owned));
            let weigh = |_: &Target| len + 1024;
            routes
                .get_or(key, weigh, lookup(site, db, path, query))
                .await
        }
        _ => lookup(site, db, path, query).await,
    }
}

async fn lookup(site: &Site, db: &Db, path: &str, query: Option<&str>) -> Result<Target, DbError> {
    let query = query.filter(|q| !q.is_empty());
    let with_query = query.map(|q| format!("{path}?{q}"));

    for candidate in with_query.iter().map(String::as_str).chain([path]) {
        if let Some((to, code)) = paths::find_redirect(db, candidate).await? {
            return Ok(Target::Redirect { to, code });
        }
    }
    // A complex component folder with SEF: the page component parses the address.
    if let Some(index) = site.folder_page(path) {
        return Ok(Target::Page(index));
    }
    for candidate in with_query.iter().map(String::as_str).chain([path]) {
        if let Some(target) = legacy(site, db, candidate).await? {
            return Ok(target);
        }
    }
    if let Some(target) = current(site, db, path).await? {
        return Ok(with_query_filter(site, target, query));
    }
    if site.project.config.search.url.as_deref() == Some(path) {
        return Ok(Target::Search);
    }
    if let Some(target) = filter(site, db, path).await? {
        return Ok(target);
    }

    // An address without a trailing slash: if a page exists with the slash, 301 to it.
    let last = path.rsplit('/').next().unwrap_or("");
    if !path.ends_with('/') && !last.contains('.') {
        let slashed = format!("{path}/");
        let found = legacy(site, db, &slashed).await?.is_some()
            || current(site, db, &slashed).await?.is_some();
        if found {
            let to = match query {
                Some(q) => format!("{slashed}?{q}"),
                None => slashed,
            };
            return Ok(Target::Redirect { to, code: 301 });
        }
    }
    Ok(Target::NotFound)
}

/// An exact legacy address match: a section, element or page.
async fn legacy(site: &Site, db: &Db, path: &str) -> Result<Option<Target>, DbError> {
    if let Some(index) = site.page_legacy.get(path) {
        return Ok(Some(Target::Page(*index)));
    }
    let Some(target) = paths::resolve_legacy(db, path).await? else {
        return Ok(None);
    };
    // Without an infoblock address mask the legacy address is the only one, so it is canonical.
    let own = |url: &mut Option<String>| {
        url.get_or_insert_with(|| path.to_owned());
    };
    Ok(match target.kind.as_str() {
        KIND_ELEMENT => elements::by_id(db, target.entity_id)
            .await?
            .filter(|e| e.active)
            .map(|mut e| {
                own(&mut e.url);
                Target::Element(e)
            }),
        KIND_SECTION => sections::by_id(db, target.entity_id)
            .await?
            .filter(|s| s.active)
            .map(|mut s| {
                own(&mut s.url);
                Target::Section(s)
            }),
        _ => None,
    })
}

/// Addresses by infoblock SEF masks, then file pages.
async fn current(site: &Site, db: &Db, path: &str) -> Result<Option<Target>, DbError> {
    if let Some(index) = site.list_urls.get(path) {
        return Ok(Some(Target::List(*index)));
    }
    if let Some(element) = elements::by_url(db, path).await? {
        return Ok(Some(Target::Element(element)));
    }
    if let Some(section) = sections::by_url(db, path).await? {
        return Ok(Some(Target::Section(section)));
    }
    Ok(site.page_urls.get(path).map(|index| Target::Page(*index)))
}

/// The infoblock and the filter base address for a list or section.
fn filter_base(site: &Site, target: &Target) -> Option<(usize, String)> {
    let (index, url) = match target {
        Target::List(index) => (*index, list_url(&site.project, *index)?),
        Target::Section(row) => (*site.iblock_ids.get(&row.iblock_id)?, row.url.clone()?),
        _ => return None,
    };
    site.project.iblocks[index]
        .has_filter()
        .then_some((index, url))
}

fn filter_target(
    site: &Site,
    target: Target,
    base: (usize, String),
    spec: FilterSpec,
    from_query: bool,
) -> Target {
    let (index, base) = base;
    let section = match target {
        Target::Section(row) => Some(row),
        _ => None,
    };
    let schema = &site.project.iblocks[index];
    // A Bitrix-format address needs value labels; a short one does not.
    let known = match schema.header.filter_urls {
        FilterUrls::Bitrix => known_values(site, schema, section.as_ref().map(|s| s.id)),
        FilterUrls::Short => BTreeMap::new(),
    };
    let canonical = spec.url(&base, schema, |code| {
        known.get(code).cloned().unwrap_or_default()
    });
    Target::Filter(Box::new(FilterTarget {
        index,
        section,
        spec,
        base,
        canonical,
        from_query,
    }))
}

/// A list or section with filter form parameters: `?f.city=moskva`.
fn with_query_filter(site: &Site, target: Target, query: Option<&str>) -> Target {
    let Some(base) = filter_base(site, &target) else {
        return target;
    };
    let schema = &site.project.iblocks[base.0];
    match query.and_then(|q| FilterSpec::from_query(q, schema)) {
        None => target,
        Some(Ok(spec)) => filter_target(site, target, base, spec, true),
        Some(Err(_)) => Target::NotFound,
    }
}

/// A filter address: `<list>/f/<code>-<values>/` or the legacy `<list>/filter/…/apply/`.
/// A non-canonical new-format address is redirected to the canonical one;
/// the legacy format is served as is, with a `canonical` link to the canonical address
/// (short or, with `filter_urls = "bitrix"`, in the Bitrix format).
async fn filter(site: &Site, db: &Db, path: &str) -> Result<Option<Target>, DbError> {
    let Some(parts) = split_path(path) else {
        return Ok(None);
    };
    let found = match legacy(site, db, parts.base).await? {
        Some(target) => Some(target),
        None => current(site, db, parts.base).await?,
    };
    let Some(target) = found else {
        return Ok(None);
    };
    let Some(base) = filter_base(site, &target) else {
        return Ok(None);
    };
    let schema = &site.project.iblocks[base.0];
    let spec = if parts.legacy {
        // 1C-Bitrix silently skipped unknown properties and values.
        let section = match &target {
            Target::Section(row) => Some(row.id),
            _ => None,
        };
        let known = known_values(site, schema, section);
        LegacyFilter::parse(parts.segments, schema)
            .resolve(schema, |code| known.get(code).cloned().unwrap_or_default())
    } else {
        match FilterSpec::parse_canonical(parts.segments, schema) {
            Ok(spec) => spec,
            Err(_) => return Ok(Some(Target::NotFound)),
        }
    };
    let target = filter_target(site, target, base, spec, false);
    if let Target::Filter(f) = &target {
        if !parts.legacy && f.canonical != path {
            return Ok(Some(Target::Redirect {
                to: f.canonical.clone(),
                code: 301,
            }));
        }
    }
    Ok(Some(target))
}

/// Property values present in a list or section: `code → [(key, label)]`.
/// Lists come from the schema, everything else from search index facets.
fn known_values(
    site: &Site,
    schema: &IblockSchema,
    section: Option<i64>,
) -> BTreeMap<String, Vec<(String, String)>> {
    let mut known: BTreeMap<String, Vec<(String, String)>> = schema
        .properties
        .iter()
        .filter(|p| p.filterable && !p.values.is_empty())
        .map(|p| {
            let all = serde_json::Value::from(p.values.clone());
            (p.code.clone(), value_keys(p, &all))
        })
        .collect();
    let Some(index) = &site.search else {
        return known;
    };
    let empty = FilterSpec::default();
    let query = ListQuery {
        schema,
        section,
        filter: &empty,
        offset: 0,
        limit: 0,
        now: bystrex_search::now(),
    };
    match index.list(&query) {
        Ok(result) => {
            for facet in result.facets {
                let values = known.entry(facet.code).or_default();
                for v in facet.values {
                    if !values.iter().any(|(k, _)| *k == v.key) {
                        values.push((v.key, v.label));
                    }
                }
            }
        }
        Err(err) => tracing::warn!("filter values from the index: {err}"),
    }
    known
}
