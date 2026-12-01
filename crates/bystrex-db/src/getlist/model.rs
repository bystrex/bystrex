//! Data for a query: infoblocks with schemas, sections, elements with section
//! links and linked elements. Loaded in one pass; then filtering,
//! sorting and row shape are computed in memory.

use std::collections::{BTreeMap, HashMap};

use bystrex_core::schema::{IblockHeader, PropertySchema, PropertyType};
use serde_json::{Map, Value};
use sqlx::{AssertSqlSafe, FromRow};

use super::value::{self, Val};
use crate::error::DbError;
use crate::iblocks;
use crate::pool::Db;

#[derive(Debug, Clone, FromRow)]
pub(crate) struct Item {
    pub id: i64,
    pub iblock_id: i64,
    pub section_id: Option<i64>,
    pub xml_id: Option<String>,
    pub code: String,
    pub name: String,
    pub sort: i64,
    pub active: bool,
    pub active_from: Option<String>,
    pub active_to: Option<String>,
    pub preview_text: Option<String>,
    pub detail_text: Option<String>,
    pub props: String,
    pub url: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub preview_text_type: Option<String>,
    pub detail_text_type: Option<String>,
    pub preview_picture: Option<i64>,
    pub detail_picture: Option<i64>,
    pub tags: Option<String>,
}

pub(crate) struct Element {
    pub item: Item,
    pub props: Map<String, Value>,
    /// All sections of the element, the main one first.
    pub sections: Vec<i64>,
}

pub(crate) struct Iblock {
    pub header: Option<IblockHeader>,
    pub props: Vec<PropertySchema>,
    pub code: String,
    pub name: String,
}

impl Iblock {
    pub fn props(&self) -> &[PropertySchema] {
        &self.props
    }

    /// The applied schema from `iblocks.schema_json`: title and properties.
    pub(crate) fn from_json(code: String, name: String, json: &str) -> Self {
        let mut stored = match serde_json::from_str(json) {
            Ok(Value::Object(map)) => map,
            _ => Map::new(),
        };
        let props = stored
            .remove("properties")
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        stored.remove("landings");
        let header = serde_json::from_value(Value::Object(stored)).ok();
        Self {
            header,
            props,
            code,
            name,
        }
    }
}

pub(crate) struct Section {
    pub parent: Option<i64>,
    pub code: String,
    pub active: bool,
}

/// Conditions selected already in SQL: infoblocks, IDs, activity.
#[derive(Debug, Default)]
pub(crate) struct Prefilter {
    pub iblocks: Option<Vec<i64>>,
    pub ids: Option<Vec<i64>>,
    pub active: Option<bool>,
}

pub(crate) struct Ctx {
    pub iblocks: BTreeMap<i64, Iblock>,
    pub sections: HashMap<i64, Section>,
    pub elements: Vec<Element>,
    /// Linked elements for `PROPERTY_<CODE>.<FIELD>`.
    pub links: HashMap<i64, Element>,
    /// "Now" in seconds, site local time.
    pub now: i64,
}

const SELECT: &str = "SELECT id, iblock_id, section_id, xml_id, code, name, sort, active, \
    active_from, active_to, preview_text, detail_text, props, url, created_at, updated_at, \
    preview_text_type, detail_text_type, preview_picture, detail_picture, tags \
    FROM elements e WHERE (?1 IS NULL OR iblock_id IN (SELECT value FROM json_each(?1))) \
    AND (?2 IS NULL OR id IN (SELECT value FROM json_each(?2))) AND (?3 IS NULL OR active = ?3)";

async fn load_elements(db: &Db, pre: &Prefilter) -> Result<Vec<Element>, DbError> {
    let iblocks = pre
        .iblocks
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let ids = pre.ids.as_ref().map(serde_json::to_string).transpose()?;
    let items = sqlx::query_as::<_, Item>(AssertSqlSafe(format!("{SELECT} ORDER BY id")))
        .bind(&iblocks)
        .bind(&ids)
        .bind(pre.active)
        .fetch_all(db.read())
        .await?;
    let extra: Vec<(i64, i64)> = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT es.element_id, es.section_id FROM element_sections es \
         WHERE es.element_id IN (SELECT id FROM ({SELECT})) ORDER BY es.element_id, es.section_id"
    )))
    .bind(&iblocks)
    .bind(&ids)
    .bind(pre.active)
    .fetch_all(db.read())
    .await?;
    let mut more: HashMap<i64, Vec<i64>> = HashMap::new();
    for (element, section) in extra {
        more.entry(element).or_default().push(section);
    }
    Ok(items
        .into_iter()
        .map(|item| {
            let props = match serde_json::from_str(&item.props) {
                Ok(Value::Object(map)) => map,
                _ => Map::new(),
            };
            let mut sections: Vec<i64> = item.section_id.into_iter().collect();
            for s in more.remove(&item.id).unwrap_or_default() {
                if !sections.contains(&s) {
                    sections.push(s);
                }
            }
            Element {
                item,
                props,
                sections,
            }
        })
        .collect())
}

impl Ctx {
    pub async fn load(db: &Db, pre: &Prefilter, now: i64) -> Result<Self, DbError> {
        let mut blocks = BTreeMap::new();
        for row in iblocks::list(db).await? {
            let iblock = Iblock::from_json(row.code, row.name, &row.schema_json);
            blocks.insert(row.id, iblock);
        }
        let rows: Vec<(i64, Option<i64>, String, bool)> =
            sqlx::query_as("SELECT id, parent_id, code, active FROM sections")
                .fetch_all(db.read())
                .await?;
        let sections = rows
            .into_iter()
            .map(|(id, parent, code, active)| {
                (
                    id,
                    Section {
                        parent,
                        code,
                        active,
                    },
                )
            })
            .collect();
        Ok(Self {
            iblocks: blocks,
            sections,
            elements: load_elements(db, pre).await?,
            links: HashMap::new(),
            now,
        })
    }

    /// Loads the elements referenced by link properties.
    pub async fn load_links(&mut self, db: &Db) -> Result<(), DbError> {
        let mut ids: Vec<i64> = Vec::new();
        for el in &self.elements {
            for prop in self.iblock_props(el.item.iblock_id) {
                if prop.kind == PropertyType::Element {
                    ids.extend(raw_values(el, &prop.code).filter_map(value::int));
                }
            }
        }
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            return Ok(());
        }
        let pre = Prefilter {
            ids: Some(ids),
            ..Prefilter::default()
        };
        for el in load_elements(db, &pre).await? {
            self.links.insert(el.item.id, el);
        }
        Ok(())
    }

    pub fn iblock_props(&self, iblock: i64) -> &[PropertySchema] {
        self.iblocks.get(&iblock).map_or(&[], Iblock::props)
    }

    /// Infoblock property by code (case-insensitive) or by numeric ID.
    pub fn prop(&self, iblock: i64, code: &str) -> Option<&PropertySchema> {
        find_prop(self.iblock_props(iblock), code)
    }

    /// A property among the `scope` infoblocks (empty means all).
    pub fn find_prop(&self, scope: &[i64], code: &str) -> Option<&PropertySchema> {
        self.iblocks
            .iter()
            .filter(|(id, _)| scope.is_empty() || scope.contains(id))
            .find_map(|(_, ib)| find_prop(ib.props(), code))
    }

    /// The section and all its ancestors are active.
    pub fn globally_active(&self, mut id: i64) -> bool {
        for _ in 0..1000 {
            let Some(s) = self.sections.get(&id) else {
                return false;
            };
            if !s.active {
                return false;
            }
            match s.parent {
                Some(p) => id = p,
                None => return true,
            }
        }
        false
    }

    /// Sections `roots` and all their descendants.
    pub fn subtree(&self, roots: &[i64]) -> Vec<i64> {
        let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
        for (id, s) in &self.sections {
            if let Some(p) = s.parent {
                children.entry(p).or_default().push(*id);
            }
        }
        let mut out: Vec<i64> = roots.to_vec();
        let mut i = 0;
        while i < out.len() {
            for c in children.get(&out[i]).into_iter().flatten() {
                if !out.contains(c) {
                    out.push(*c);
                }
            }
            i += 1;
        }
        out
    }

    pub fn linked(&self, id: i64) -> Option<&Element> {
        self.links.get(&id)
    }
}

pub(crate) fn find_prop<'a>(props: &'a [PropertySchema], code: &str) -> Option<&'a PropertySchema> {
    props.iter().find(|p| {
        p.code.eq_ignore_ascii_case(code) || p.legacy_id.is_some_and(|id| id.to_string() == code)
    })
}

/// Element property values: a multiple one value by value; empty ones are skipped.
pub(crate) fn raw_values<'a>(el: &'a Element, code: &str) -> impl Iterator<Item = &'a Value> {
    let value = el.props.get(code);
    let items: Box<dyn Iterator<Item = &Value>> = match value {
        Some(Value::Array(items)) => Box::new(items.iter()),
        Some(v) => Box::new(std::iter::once(v)),
        None => Box::new(std::iter::empty()),
    };
    items.filter(|v| !matches!(v, Value::Null) && !matches!(v, Value::String(s) if s.is_empty()))
}

/// Property value for comparison: a list by option ID, numbers and links as a number.
pub(crate) fn prop_val(prop: &PropertySchema, raw: &Value) -> Option<Val> {
    Some(match prop.kind {
        PropertyType::Enum => match raw {
            Value::Number(_) => Val::Num(value::num(raw)),
            _ => Val::Num(*prop.value_ids.get(&value::text(raw))? as f64),
        },
        PropertyType::Number | PropertyType::Element | PropertyType::Section => {
            Val::Num(value::num(raw))
        }
        _ => Val::Text(value::text(raw)),
    })
}

/// Text of a value: for a list, the option text.
pub(crate) fn prop_text(prop: &PropertySchema, raw: &Value) -> String {
    if prop.kind == PropertyType::Enum {
        if let Value::Number(_) = raw {
            let id = value::int(raw);
            if let Some((text, _)) = prop.value_ids.iter().find(|(_, v)| Some(**v) == id) {
                return text.clone();
            }
        }
    }
    value::text(raw)
}
