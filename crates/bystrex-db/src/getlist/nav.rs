//! Navigation: `nTopCount`/`nOffset` give a slice without counting
//! pages; `nPageSize`/`iNumPage` give a page. A number out of range gives the first
//! page, or an empty one with `checkOutOfRange`.

use serde::Serialize;
use serde_json::Value;

use super::value::num;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct NavInfo {
    pub page_count: u64,
    /// Number of the returned page; `None` means the page is out of range.
    pub page: Option<u64>,
    pub record_count: u64,
    pub page_size: u64,
}

fn count(value: Option<&Value>) -> u64 {
    value.map_or(0.0, num).max(0.0) as u64
}

fn flag(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s.eq_ignore_ascii_case("Y") || s == "1",
        Some(v @ Value::Number(_)) => num(v) != 0.0,
        _ => false,
    }
}

/// Applies navigation to rows.
pub(crate) fn apply<T>(rows: Vec<T>, nav: Option<&Value>) -> (Vec<T>, Option<NavInfo>) {
    let Some(Value::Object(nav)) = nav else {
        return (rows, None);
    };
    let top = count(nav.get("nTopCount"));
    if top > 0 {
        let offset = count(nav.get("nOffset"));
        let rows = rows
            .into_iter()
            .skip(usize::try_from(offset).unwrap_or(usize::MAX))
            .take(usize::try_from(top).unwrap_or(usize::MAX))
            .collect();
        return (rows, None);
    }
    let size = count(nav.get("nPageSize"));
    if size == 0 {
        return (rows, None);
    }
    let record_count = rows.len() as u64;
    let page_count = record_count.div_ceil(size);
    let wanted = count(nav.get("iNumPage")).max(1);
    let page = if wanted <= page_count.max(1) {
        Some(wanted)
    } else if flag(nav.get("checkOutOfRange")) {
        None
    } else {
        Some(1)
    };
    let rows = match page {
        Some(page) => rows
            .into_iter()
            .skip(usize::try_from((page - 1) * size).unwrap_or(usize::MAX))
            .take(usize::try_from(size).unwrap_or(usize::MAX))
            .collect(),
        None => Vec::new(),
    };
    let info = NavInfo {
        page_count,
        page,
        record_count,
        page_size: size,
    };
    (rows, Some(info))
}
