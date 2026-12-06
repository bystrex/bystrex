//! Template data from the database. Templates render outside the async code
//! (`crate::blocking::run`), so queries run through `Handle::block_on`. Results are
//! kept while the data is unchanged ([`bystrex_db::memo`]): a block on every
//! page does not query the database on every request.

use std::sync::Arc;

use bystrex_core::menu::MenuItem;
use bystrex_core::Project;
use bystrex_db::memo::{json_weight, Memo};
use bystrex_db::{elements, iblocks, sections, Db};
use serde_json::{Map, Value as Json};

use crate::blocks::DataSource;
use crate::compat::{ComponentData, PageRequest};
use crate::view::{element_json, section_json};

/// Memory for kept block data, bytes.
const KEPT: u64 = 32 << 20;

/// Kept block data of one site version.
pub(crate) struct Kept {
    iblocks: Memo<String, Option<i64>>,
    elements: Memo<(String, u32), Vec<Json>>,
    sections: Memo<String, Vec<Json>>,
    menus: Memo<(String, usize), Vec<MenuItem>>,
    components: Memo<String, Option<ComponentData>>,
}

impl Kept {
    pub(crate) fn new(db: &Db) -> Self {
        Self {
            iblocks: Memo::new(db, 1 << 20),
            elements: Memo::new(db, KEPT / 4),
            sections: Memo::new(db, KEPT / 8),
            menus: Memo::new(db, KEPT / 8),
            components: Memo::new(db, KEPT / 2),
        }
    }
}

fn jsons_weight(items: &[Json]) -> usize {
    items.iter().map(json_weight).sum()
}

/// The key of a component call whose data may be kept: not a random
/// selection and not a form post.
fn component_key(
    name: &str,
    given: &Map<String, Json>,
    request: &PageRequest<'_>,
) -> Option<String> {
    let params = serde_json::to_string(given).ok()?;
    if !request.post.is_empty() || params.to_ascii_lowercase().contains("rand") {
        return None;
    }
    Some(format!(
        "{name}\n{params}\n{}\n{}",
        request.path, request.query
    ))
}

/// Template data from the database.
pub struct DbSource {
    pub db: Db,
    pub handle: tokio::runtime::Handle,
    pub(crate) scripts: crate::own_component::Scripts,
    /// The site search index for `bx:search.page`.
    pub search: Option<Arc<bystrex_search::SearchIndex>>,
    pub(crate) kept: Kept,
}

impl DbSource {
    fn iblock(&self, code: &str) -> Result<Option<i64>, String> {
        let load = || {
            self.handle
                .block_on(iblocks::by_code(&self.db, code))
                .map(|row| row.map(|r| r.id))
                .map_err(text)
        };
        let kept = &self.kept.iblocks;
        kept.get_or_blocking(code.to_owned(), |_| code.len(), load)
    }
}

impl DataSource for DbSource {
    fn own_component(&self, name: &str, params: &Json) -> Option<Result<Json, String>> {
        crate::own_component::call(&self.scripts.components, &self.handle, name, params)
    }

    fn modify(&self, folder: &str, result: Json, params: &Json) -> Result<Option<Json>, String> {
        let modifiers = &self.scripts.modifiers;
        crate::result_modifier::call(modifiers, &self.handle, folder, result, params).map(Some)
    }

    fn elements(&self, iblock: &str, limit: u32) -> Result<Vec<Json>, String> {
        let load = || {
            let Some(id) = self.iblock(iblock)? else {
                return Ok(Vec::new());
            };
            let rows = self
                .handle
                .block_on(elements::list(&self.db, id, None, limit, 0))
                .map_err(text)?;
            Ok(rows.iter().map(element_json).collect())
        };
        let key = (iblock.to_owned(), limit);
        let kept = &self.kept.elements;
        kept.get_or_blocking(key, |items| jsons_weight(items), load)
    }

    fn iblock_id(&self, iblock: &str) -> Option<i64> {
        self.iblock(iblock).ok().flatten()
    }

    fn component(
        &self,
        project: &Project,
        name: &str,
        given: &Map<String, Json>,
        request: &PageRequest<'_>,
    ) -> Result<Option<ComponentData>, String> {
        let load = || {
            self.handle
                .block_on(crate::compat::component(
                    &self.db,
                    project,
                    self.search.as_deref(),
                    name,
                    given,
                    request,
                ))
                .map_err(text)
        };
        let Some(key) = component_key(name, given, request) else {
            return load();
        };
        let weigh = |data: &Option<ComponentData>| {
            let size = data.as_ref().map_or(0, |d| {
                json_weight(&d.result)
                    + d.params
                        .iter()
                        .map(|(k, v)| k.len() + json_weight(v))
                        .sum::<usize>()
            });
            size + key.len()
        };
        self.kept
            .components
            .get_or_blocking(key.clone(), weigh, load)
    }

    fn sections(&self, iblock: &str) -> Result<Vec<Json>, String> {
        let load = || {
            let Some(id) = self.iblock(iblock)? else {
                return Ok(Vec::new());
            };
            let rows = self
                .handle
                .block_on(sections::children(&self.db, id, None))
                .map_err(text)?;
            Ok(rows.iter().map(section_json).collect())
        };
        let kept = &self.kept.sections;
        kept.get_or_blocking(iblock.to_owned(), |items| jsons_weight(items), load)
    }

    fn menu_sections(&self, iblock: &str, depth: usize) -> Result<Vec<MenuItem>, String> {
        let load = || {
            let Some(id) = self.iblock(iblock)? else {
                return Ok(Vec::new());
            };
            let tree = self
                .handle
                .block_on(sections::tree(&self.db, id))
                .map_err(text)?;
            Ok(crate::menu_sections::items(&tree, depth))
        };
        let weigh = |items: &Vec<MenuItem>| items.len() * 256;
        let key = (iblock.to_owned(), depth);
        self.kept.menus.get_or_blocking(key, weigh, load)
    }
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}
