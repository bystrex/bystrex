//! Infoblock element list with filtering, sorting, navigation,
//! grouping and field selection in Bitrix style. Examples are in
//! `fixtures/compat/getlist-cases.json`.
//!
//! Infoblocks, IDs and activity from the top-level filter are selected in SQL;
//! the rest (filtering by Bitrix string comparison rules, sorting,
//! navigation and row shape) happens in memory.

mod collate;
mod eval;
mod fields;
mod filter;
mod full;
mod logic;
pub(crate) mod model;
mod nav;
mod order;
mod row;
pub(crate) mod value;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub use nav::NavInfo;
pub use row::template as template_row;

use crate::error::DbError;
use crate::pool::Db;

/// Query arguments, as for the Bitrix element list.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ListParams {
    /// Sorting `{field: direction}`; if not passed, `SORT` ascending;
    /// an empty object means no sorting.
    pub order: Option<Value>,
    pub filter: Map<String, Value>,
    /// Grouping: `[]` returns the record count, `[fields]` rows with `CNT`.
    pub group: Option<Vec<String>>,
    pub nav: Option<Value>,
    /// Row fields; empty means the element's full field set.
    pub select: Vec<String>,
    /// A row "for the template": values are escaped, originals are under `~KEY`.
    pub template: bool,
    /// "Now" for `ACTIVE_DATE` (`YYYY-MM-DD HH:MM:SS`); the site's current time by default.
    #[serde(skip)]
    pub now: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ListResult {
    pub rows: Vec<Map<String, Value>>,
    /// Record count, for `[]` grouping.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nav: Option<NavInfo>,
}

fn has_link_key(map: &Map<String, Value>) -> bool {
    map.iter()
        .any(|(k, v)| k.contains('.') || matches!(v, Value::Object(sub) if has_link_key(sub)))
}

fn needs_links(params: &ListParams) -> bool {
    has_link_key(&params.filter)
        || matches!(&params.order, Some(Value::Object(o)) if o.keys().any(|k| k.contains('.')))
        || params.select.iter().any(|s| s.contains('.'))
        || params.group.iter().flatten().any(|s| s.contains('.'))
}

async fn now(db: &Db, given: Option<&str>) -> Result<i64, DbError> {
    let text = match given {
        Some(t) => t.to_owned(),
        None => {
            sqlx::query_scalar("SELECT strftime('%Y-%m-%d %H:%M:%S', 'now', ?1)")
                .bind(db.now_modifier())
                .fetch_one(db.read())
                .await?
        }
    };
    value::stored_date(&text)
        .ok_or_else(|| DbError::InvalidArgument(format!("date \"{text}\" not recognized")))
}

/// Element query.
pub async fn list(db: &Db, params: &ListParams) -> Result<ListResult, DbError> {
    let now = now(db, params.now.as_deref()).await?;
    let pre = filter::prefilter(&params.filter);
    let mut ctx = model::Ctx::load(db, &pre, now).await?;
    if needs_links(params) {
        ctx.load_links(db).await?;
    }
    let node = filter::parse(&ctx, &params.filter)?;
    let matched: Vec<usize> = (0..ctx.elements.len())
        .filter(|&i| eval::matches(&ctx, &ctx.elements[i], &node))
        .collect();
    if params.group.as_ref().is_some_and(Vec::is_empty) {
        return Ok(ListResult {
            count: Some(matched.len() as u64),
            ..ListResult::default()
        });
    }
    let scope = filter::scope(&params.filter).unwrap_or_default();
    let order = order::parse(&ctx, &scope, params.order.as_ref());
    let fields = params.group.as_deref().unwrap_or(&params.select);
    let cols = row::columns(&ctx, &scope, fields, &order);
    let mut expand: Vec<filter::PropRef> =
        cols.iter().filter_map(row::Col::prop).cloned().collect();
    expand.extend(order.iter().filter_map(|by| match &by.key {
        order::Key::Target(filter::Target::Prop(p)) | order::Key::PropSort(p) => Some(p.clone()),
        _ => None,
    }));
    let mut seen = Vec::new();
    expand.retain(|p| {
        let fresh = !seen.contains(&p.code);
        seen.push(p.code.clone());
        fresh
    });
    let rows = order::sort(&ctx, order::expand(&ctx, &matched, &expand), &order);
    if params.group.is_some() {
        let grouped = row::group(&ctx, &rows, &cols);
        let (rows, nav) = nav::apply(grouped, params.nav.as_ref());
        return Ok(ListResult {
            rows,
            count: None,
            nav,
        });
    }
    let (rows, nav) = nav::apply(rows, params.nav.as_ref());
    let rows = rows
        .iter()
        .map(|r| {
            let map = row::render(&ctx, r, &cols, false, params.template);
            if params.template {
                row::template(map)
            } else {
                map
            }
        })
        .collect();
    Ok(ListResult {
        rows,
        count: None,
        nav,
    })
}
