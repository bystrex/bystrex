//! `bx:search.page` parameters: normalization as in
//! the search component, `arParams` for the template and the search scope from `arrFILTER`
//! and the selected `where`.

use bystrex_core::compat::text::escape_ex;
use bystrex_core::iblock_types::type_of;
use bystrex_core::Project;
use bystrex_search::Scope;
use serde_json::{json, Map, Value};

use super::params::text;

/// Parameters after normalization.
pub struct Params {
    pub show_when: bool,
    pub show_where: bool,
    pub arr_where: Vec<String>,
    pub page_size: u64,
    pub pager_title: String,
    pub pager_show_always: bool,
    pub default_by_date: bool,
    pub guess_layout: bool,
    pub tags_inherit: bool,
}

pub(super) fn list(given: &Map<String, Value>, key: &str) -> Vec<String> {
    match given.get(key) {
        Some(Value::Array(items)) => items.iter().map(scalar).collect(),
        Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
        Some(v @ Value::Number(_)) => vec![scalar(v)],
        _ => Vec::new(),
    }
}

fn scalar(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

impl Params {
    pub fn parse(given: &Map<String, Value>) -> Self {
        let is = |key: &str, value: &str| text(given, key) == value;
        let count = given
            .get("PAGE_RESULT_COUNT")
            .map_or(0, super::template_params::php_int);
        let title = text(given, "PAGER_TITLE");
        Self {
            show_when: is("SHOW_WHEN", "Y"),
            show_where: !is("SHOW_WHERE", "N"),
            arr_where: match given.get("arrWHERE") {
                Some(Value::Array(items)) => items.iter().map(scalar).collect(),
                _ => Vec::new(),
            },
            page_size: u64::try_from(count).ok().filter(|n| *n > 0).unwrap_or(50),
            pager_title: if title.is_empty() {
                "Search results".into()
            } else {
                title
            },
            pager_show_always: !is("PAGER_SHOW_ALWAYS", "N"),
            default_by_date: is("DEFAULT_SORT", "date"),
            guess_layout: !is("USE_LANGUAGE_GUESS", "N"),
            tags_inherit: is("TAGS_INHERIT", "Y"),
        }
    }

    /// The template's `arParams`: each call parameter with a `~` pair, normalized ones
    /// on top, as after the component code.
    pub fn view(&self, given: &Map<String, Value>) -> Map<String, Value> {
        let mut out = Map::new();
        for (key, raw) in given {
            out.insert(key.clone(), super::escape_deep(raw));
            out.insert(format!("~{key}"), raw.clone());
        }
        let escaped = |items: &[String]| -> Value {
            Value::Array(items.iter().map(|s| json!(escape_ex(s))).collect())
        };
        let cache = match given.get("CACHE_TIME") {
            _ if text(given, "CACHE_TYPE") == "N" => json!(0),
            None => json!(3600),
            Some(v) => v.clone(),
        };
        let pairs = [
            ("SHOW_WHEN", json!(self.show_when)),
            ("SHOW_WHERE", json!(self.show_where)),
            ("arrWHERE", escaped(&self.arr_where)),
            ("PAGE_RESULT_COUNT", json!(self.page_size)),
            ("PAGER_TITLE", json!(escape_ex(&self.pager_title))),
            ("PAGER_SHOW_ALWAYS", json!(self.pager_show_always)),
            (
                "USE_TITLE_RANK",
                json!(text(given, "USE_TITLE_RANK") == "Y"),
            ),
            (
                "PAGER_TEMPLATE",
                json!(escape_ex(&text(given, "PAGER_TEMPLATE"))),
            ),
            (
                "DEFAULT_SORT",
                json!(if self.default_by_date { "date" } else { "rank" }),
            ),
            ("CHECK_DATES", json!(text(given, "CHECK_DATES") == "Y")),
            ("CACHE_TIME", cache),
        ];
        for (key, value) in pairs {
            out.insert(key.to_owned(), value);
        }
        out
    }
}

/// Site infoblocks: code, type and number in the database.
pub struct Iblock {
    pub code: String,
    pub type_id: String,
    pub id: i64,
}

pub fn iblocks(project: &Project, rows: &[bystrex_db::iblocks::IblockRow]) -> Vec<Iblock> {
    project
        .iblocks
        .iter()
        .filter_map(|schema| {
            let row = rows.iter().find(|r| r.code == schema.code())?;
            Some(Iblock {
                code: schema.code().to_owned(),
                type_id: type_of(schema).to_owned(),
                id: row.id,
            })
        })
        .collect()
}

/// The scope from `arrFILTER`: `main` means pages, `iblock_<type>` with
/// `arrFILTER_iblock_<type>` (infoblock numbers or `all`) means elements. Empty
/// or `no` means no limits (`None`). `arrFILTER_main` addresses do not narrow
/// the scope: all pages are searched.
pub fn filter_scope(given: &Map<String, Value>, iblocks: &[Iblock]) -> Option<Scope> {
    scope_of(given, "arrFILTER", iblocks)
}

/// The scope from the module list `key` and its refinements `<key>_<module>`: suggestion
/// categories `CATEGORY_<n>` are set the same way.
pub fn scope_of(given: &Map<String, Value>, key: &str, iblocks: &[Iblock]) -> Option<Scope> {
    let mut scope = Scope::default();
    let mut any = false;
    for item in list(given, key) {
        if item == "main" {
            scope.pages = true;
            any = true;
        } else if let Some(type_id) = item.strip_prefix("iblock_") {
            any = true;
            let ids: Vec<i64> = list(given, &format!("{key}_{item}"))
                .iter()
                .filter(|v| v.as_str() != "all")
                .map(|v| super::template_params::php_int(&json!(v)))
                .collect();
            for iblock in iblocks.iter().filter(|i| i.type_id == type_id) {
                if (ids.is_empty() || ids.contains(&iblock.id))
                    && !scope.iblocks.contains(&iblock.code)
                {
                    scope.iblocks.push(iblock.code.clone());
                }
            }
        } else if item != "no" && !item.is_empty() {
            // A module Bystrex does not have: adds nothing to the search.
            any = true;
        }
    }
    any.then_some(scope)
}

/// The selected scope `where`: `main` means pages, `iblock[_<type>]` means
/// elements; another module means nothing. Narrows the `scope`.
pub fn narrow(scope: Option<Scope>, place: &str, iblocks: &[Iblock]) -> Option<Scope> {
    if place.is_empty() {
        return scope;
    }
    let (module, part) = place.split_once('_').unwrap_or((place, ""));
    let mut chosen = Scope::default();
    match module {
        "main" => chosen.pages = true,
        "iblock" => {
            chosen.iblocks = iblocks
                .iter()
                .filter(|i| part.is_empty() || i.type_id == part)
                .map(|i| i.code.clone())
                .collect();
        }
        _ => {}
    }
    Some(match scope {
        None => chosen,
        Some(scope) => Scope {
            pages: scope.pages && chosen.pages,
            iblocks: scope
                .iblocks
                .into_iter()
                .filter(|c| chosen.iblocks.contains(c))
                .collect(),
        },
    })
}

/// Scopes to choose from: `iblock_<type>` from `arrWHERE` with the type name.
pub fn dropdown(project: &Project, arr_where: &[String]) -> Value {
    let types = project.all_iblock_types();
    let mut out = Map::new();
    for code in arr_where {
        if let Some(type_id) = code.strip_prefix("iblock_") {
            if let Some(t) = types.iter().find(|t| t.id == type_id) {
                out.insert(code.clone(), json!(escape_ex(&t.name)));
            }
        }
    }
    super::php_map(out)
}
