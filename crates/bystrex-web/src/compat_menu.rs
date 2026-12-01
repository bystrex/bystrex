//! The `bx:menu` block: its own `items` data and the `bitrix:menu` component's `arResult`:
//! items as a flat list, selection and
//! `CHAIN` as in Bitrix. Strings are escaped: the migrated template outputs
//! them without escaping again.

use bystrex_core::menu::{Level, Menu, MenuItem};
use bystrex_core::Project;
use minijinja::value::{Kwargs, Serde};
use minijinja::{Error, State, Value};
use serde_json::{json, Value as Json};

use crate::blocks::{invalid, DataSource};
use crate::compat_blocks::{self, escape};
use crate::menu_sections;

/// The menu: its own `items` data and the Bitrix menu component's `arResult`.
/// A site menu is `menu/<site ID>/<name>.toml`, otherwise the shared `menu/<name>.toml`.
pub(crate) fn menu(
    project: &Project,
    source: &dyn DataSource,
    state: &mut State,
    kwargs: &Kwargs,
) -> Result<Value, Error> {
    let menu_name: String = match kwargs.get::<Option<String>>("name")? {
        Some(name) => name,
        None => kwargs.get("ROOT_MENU_TYPE")?,
    };
    let max_level: Option<Value> = kwargs.get("MAX_LEVEL")?;
    let max_level = max_level
        .and_then(|v| v.to_string().trim().parse::<usize>().ok())
        .unwrap_or(1);
    let flag = |key: &str| -> Result<bool, Error> {
        let value: Option<Value> = kwargs.get(key)?;
        // A string is a Bitrix flag: only `"Y"`; `"N"` is truthy in Jinja.
        Ok(value.is_some_and(|v| match v.as_str() {
            Some(s) => s == "Y",
            None => v.is_true(),
        }))
    };
    let child_name: Option<String> = kwargs.get("CHILD_MENU_TYPE")?;
    let multi = flag("ALLOW_MULTI_SELECT")?;
    let per_level = flag("CACHE_SELECTED_ITEMS")?;
    let folder = compat_blocks::folder("menu", kwargs)?;
    kwargs.assert_all_used()?;
    let site_id = state
        .lookup("site")
        .and_then(|s| s.get_attr("id").ok())
        .and_then(|id| id.as_str().map(str::to_owned));
    let find = |name: &str| {
        site_id
            .as_ref()
            .and_then(|id| project.menus.get(&format!("{id}/{name}")))
            .or_else(|| project.menus.get(name))
    };
    let menu = find(&menu_name).ok_or_else(|| {
        invalid(format!(
            "menu \"{menu_name}\" not found: no file menu/{menu_name}.toml"
        ))
    })?;
    let child = find(child_name.as_deref().unwrap_or(&menu_name));
    let current = state
        .lookup("request")
        .and_then(|r| r.get_attr("path").ok())
        .and_then(|p| p.as_str().map(str::to_owned))
        .unwrap_or_default();
    let params = Json::Object(compat_blocks::params(kwargs)?);
    let site_dir = state
        .lookup("site")
        .and_then(|s| s.get_attr("dir").ok())
        .and_then(|d| d.as_str().map(str::to_owned))
        .unwrap_or_else(|| "/".to_owned());
    let opts = MenuOptions {
        max_level,
        multi,
        per_level,
        site_dir: &site_dir,
    };
    let expand = Expand {
        source,
        child,
        site_dir: &site_dir,
        max_level,
    };
    let items = expand
        .resolve(&expand.level(menu.for_page(&current))?, None, 1)
        .map_err(invalid)?;
    let result = if compat_blocks::needs_result(project, state, &folder) {
        menu_result(&items, &current, &opts)
    } else {
        Json::Array(Vec::new())
    };
    let extra = minijinja::context! {
        name => menu_name,
        items => Value::from(Serde(&menu_json(&items, &current))),
    };
    compat_blocks::render_folder(
        project, source, state, "menu", &folder, result, &params, extra,
    )
}

/// Building menu items: infoblock sections and the child type menu.
struct Expand<'a> {
    source: &'a dyn DataSource,
    child: Option<&'a Menu>,
    site_dir: &'a str,
    max_level: usize,
}

impl Expand<'_> {
    /// Folder menu items followed by infoblock sections (`sections`).
    fn level(&self, level: Level<'_>) -> Result<Vec<MenuItem>, Error> {
        let mut items = level.items.to_vec();
        if let Some(s) = level.sections {
            let found = self.source.menu_sections(&s.iblock, s.depth).map_err(|e| {
                invalid(format!(
                    "infoblock \"{}\" sections for the menu: {e}",
                    s.iblock
                ))
            })?;
            items.extend(found);
        }
        Ok(items)
    }

    /// Page menu items: without items whose condition cannot be migrated; a
    /// folder item without its own subitems gets the child type menu of exactly that
    /// folder, while there are no more than `max_level` levels (like `CHILD_MENU_TYPE` in
    /// Bitrix). An item with the parent's link and an infoblock section are not
    /// expanded.
    fn resolve(
        &self,
        items: &[MenuItem],
        parent: Option<&str>,
        depth: usize,
    ) -> Result<Vec<MenuItem>, String> {
        let mut out = Vec::new();
        for item in items.iter().filter(|item| item.condition.is_none()) {
            let mut item = item.clone();
            let deeper = depth < self.max_level.clamp(1, 4);
            if deeper
                && item.children.is_empty()
                && item.url.ends_with('/')
                && !external(&item.url)
                && parent != Some(item.url.as_str())
                && menu_sections::level(&item).is_none()
            {
                if let Some(sub) = self.child.and_then(|m| m.in_dir(&item.url, self.site_dir)) {
                    item.children = self.level(sub).map_err(|e| e.to_string())?;
                }
            }
            item.children = self.resolve(&item.children, Some(&item.url), depth + 1)?;
            out.push(item);
        }
        Ok(out)
    }
}

/// The menu's own data: `items` with the `active` mark.
fn menu_json(items: &[MenuItem], current: &str) -> Vec<Json> {
    items
        .iter()
        .map(|item| {
            let active = if item.url == "/" {
                current == "/"
            } else {
                current.starts_with(&item.url)
            };
            // An infoblock section goes into the common list; `depth` is its level.
            let depth = menu_sections::level(item).map_or(1, |(d, _)| d);
            json!({
                "title": item.title,
                "url": item.url,
                "active": active,
                "depth": depth,
                "children": menu_json(&item.children, current),
            })
        })
        .collect()
}

/// How to select menu items (`bitrix:menu`).
pub(crate) struct MenuOptions<'a> {
    pub max_level: usize,
    /// `ALLOW_MULTI_SELECT=Y`: all matching items are selected.
    pub multi: bool,
    /// `CACHE_SELECTED_ITEMS=Y`: the longest matching item is searched for in
    /// each level menu separately; otherwise one for the whole menu.
    pub per_level: bool,
    /// The site folder: its item stays selected next to a longer one.
    pub site_dir: &'a str,
}

/// Menu items as a flat list, like the menu component's `arResult`: levels up to
/// `max_level`, `CHAIN` holds the names of the parents and the item itself (with
/// `max_level > 1`). A link with a scheme, `mailto:`, `javascript:` or `#` gets
/// `PERMISSION = "Z"`; such an item is not selected.
pub(crate) fn menu_result(items: &[MenuItem], current: &str, opts: &MenuOptions) -> Json {
    let max = opts.max_level.clamp(1, 4);
    let mut rows = Vec::new();
    let mut hits = Vec::new();
    walk(items, current, 1, max, &[], 0, &mut rows, &mut hits);
    select(&mut rows, &hits, opts);
    Json::Array(rows)
}

/// A matching item: row, link length in characters, menu, link.
struct Hit {
    row: usize,
    len: usize,
    group: usize,
    link: String,
}

fn external(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let scheme = lower
        .split_once("://")
        .is_some_and(|(s, _)| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphabetic()));
    scheme
        || lower.starts_with("mailto:")
        || lower.starts_with("javascript:")
        || lower.starts_with('#')
}

/// Whether a link matches the page: the address starts with it (with and without `index.php`
/// for a folder); a link with parameters needs the same path and empty parameter
/// values.
fn matches(link: &str, current: &str) -> bool {
    if link.is_empty() {
        return false;
    }
    let with_index = if current.ends_with('/') {
        format!("{current}index.php")
    } else {
        current.to_owned()
    };
    if with_index.starts_with(link) || current.starts_with(link) {
        return true;
    }
    let Some((path, query)) = link.split_once('?') else {
        return false;
    };
    (path == with_index || path == current)
        && query
            .split('&')
            .filter(|p| !p.starts_with('='))
            .all(|p| p.split_once('=').is_none_or(|(_, v)| v.is_empty()))
}

#[allow(clippy::too_many_arguments)]
fn walk(
    items: &[MenuItem],
    current: &str,
    depth: usize,
    max: usize,
    chain: &[String],
    group: usize,
    out: &mut Vec<Json>,
    hits: &mut Vec<Hit>,
) {
    for (index, item) in items.iter().enumerate() {
        let kind = if item.url.contains('?') {
            "U"
        } else if item.url.ends_with('/') {
            "D"
        } else {
            "P"
        };
        let far = external(&item.url);
        let matched = item
            .additional
            .iter()
            .chain(std::iter::once(&item.url))
            .find(|link| matches(link, current));
        if let Some(link) = matched.filter(|_| !far) {
            hits.push(Hit {
                row: out.len(),
                len: link.chars().count(),
                group,
                link: link.clone(),
            });
        }
        // An infoblock section: its own level, from the menu level, without subitems.
        let section = menu_sections::level(item);
        let deeper = section.is_none() && depth < max && !item.children.is_empty();
        let (level, parent) = match section {
            Some((own, parent)) => (own + depth - 1, parent),
            None => (depth, deeper),
        };
        let mut row = json!({
            "TEXT": escape(&item.title),
            "LINK": escape(&item.url),
            "SELECTED": false,
            "PERMISSION": if far { "Z" } else { "R" },
            "ADDITIONAL_LINKS": item.additional.iter().map(|l| escape(l)).collect::<Vec<_>>(),
            "ITEM_TYPE": kind,
            "ITEM_INDEX": index,
            "PARAMS": params(item),
            "DEPTH_LEVEL": level,
            "IS_PARENT": parent,
        });
        let mut own = chain.to_vec();
        own.push(escape(&item.title));
        if max > 1 {
            row["CHAIN"] = json!(own);
        }
        let child_group = out.len() + 1;
        out.push(row);
        if deeper {
            walk(
                &item.children,
                current,
                depth + 1,
                max,
                &own,
                child_group,
                out,
                hits,
            );
        }
    }
}

/// Item `PARAMS`: empty gives `[]`, like an empty PHP array; values are escaped.
fn params(item: &MenuItem) -> Json {
    if item.params.is_empty() {
        return json!([]);
    }
    let mut out: serde_json::Map<String, Json> = item
        .params
        .iter()
        .map(|(k, v)| (k.clone(), Json::from(escape(v))))
        .collect();
    // Infoblock section values are typed, as in `bitrix:menu.sections`.
    if let Some((depth, parent)) = menu_sections::level(item) {
        out.insert(menu_sections::FROM_IBLOCK.into(), json!(true));
        out.insert("IS_PARENT".into(), json!(parent));
        out.insert("DEPTH_LEVEL".into(), json!(depth));
    }
    Json::Object(out)
}

/// Selection in item order: a longer link clears the selection of
/// the previous one, an equal or shorter one is not selected (except the site folder, when
/// there is one selection for the whole menu).
fn select(rows: &mut [Json], hits: &[Hit], opts: &MenuOptions) {
    let mut best: std::collections::HashMap<usize, (usize, usize)> = Default::default();
    for hit in hits {
        if opts.multi {
            rows[hit.row]["SELECTED"] = json!(true);
            continue;
        }
        let group = if opts.per_level { hit.group } else { 0 };
        match best.get(&group) {
            Some(&(_, len)) if hit.len <= len => {
                if !opts.per_level && hit.link == opts.site_dir {
                    rows[hit.row]["SELECTED"] = json!(true);
                }
            }
            previous => {
                if let Some(&(row, _)) = previous {
                    rows[row]["SELECTED"] = json!(false);
                }
                rows[hit.row]["SELECTED"] = json!(true);
                best.insert(group, (hit.row, hit.len));
            }
        }
    }
}

#[cfg(test)]
mod tests;
