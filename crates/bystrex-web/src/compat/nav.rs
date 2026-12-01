//! Pagination: the `NAV_RESULT` object with
//! the fields templates read, `PAGEN_1` page addresses and `NAV_STRING`.

use bystrex_core::compat::text::escape_std;
use serde_json::{json, Map, Value};

/// The page number window.
const WINDOW: u64 = 5;

/// The page number from the query string: `PAGEN_1=4`.
pub fn page_from_query(query: &str) -> u64 {
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix("PAGEN_1="))
        .and_then(|n| n.parse().ok())
        .filter(|n| *n > 0)
        .unwrap_or(1)
}

/// Parameters that do not carry over to page addresses: navigation, session and
/// Bitrix service parameters. Names are compared case-insensitively.
pub(crate) const DROP: &[&str] = &[
    "PAGEN_1",
    "SIZEN_1",
    "SHOWALL_1",
    "PHPSESSID",
    "login",
    "login_form",
    "logout",
    "register",
    "forgot_password",
    "change_password",
    "confirm_registration",
    "confirm_code",
    "confirm_user_id",
    "bitrix_include_areas",
    "clear_cache",
    "show_page_exec_time",
    "show_include_exec_time",
    "show_sql_stat",
    "show_cache_stat",
    "show_link_stat",
    "sessid",
];

/// The query string without navigation and service parameters.
fn rest_query(query: &str) -> String {
    query
        .split('&')
        .filter(|pair| {
            let key = pair.split_once('=').map_or(*pair, |(k, _)| k);
            !pair.is_empty() && !DROP.iter().any(|d| d.eq_ignore_ascii_case(key))
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// The first and last page of the window around the current one: the current is in the middle,
/// at the edges the window sticks to the first or last page.
pub fn window(page: u64, pages: u64) -> (u64, u64) {
    let half = WINDOW / 2;
    let mut start = if page > half + 1 && pages > WINDOW {
        page - half
    } else {
        1
    };
    let end = if page + half <= pages && start + WINDOW - 1 <= pages {
        start + WINDOW - 1
    } else {
        if pages >= WINDOW {
            start = pages + 1 - WINDOW;
        }
        pages
    };
    (start, end)
}

/// What is known about the selection.
pub struct Nav<'a> {
    pub title: &'a str,
    pub show_always: bool,
    pub record_count: u64,
    pub page_size: u64,
    pub page: u64,
    /// The page address without the query string, and the query string itself.
    pub path: &'a str,
    pub query: &'a str,
}

/// `NAV_RESULT` fields.
pub fn result(nav: &Nav<'_>) -> Map<String, Value> {
    let size = nav.page_size.max(1);
    let pages = nav.record_count.div_ceil(size);
    let page = nav.page.clamp(1, pages.max(1));
    let (start, end) = window(page, pages);
    // Escaped, as in Bitrix: the template inserts them into an attribute as is.
    let query = escape_std(&rest_query(nav.query));
    let path = escape_std(nav.path);
    let params = if query.is_empty() {
        format!("{path}?")
    } else {
        format!("{path}?{query}&")
    };
    let first = if nav.record_count == 0 {
        0
    } else {
        (page - 1) * size + 1
    };
    let last = (page * size).min(nav.record_count);
    let value = json!({
        "NavShowAlways": nav.show_always,
        "NavTitle": nav.title,
        "NavRecordCount": nav.record_count,
        "NavPageCount": pages,
        "NavPageNomer": page,
        "NavPageSize": size,
        "bShowAll": false,
        "NavShowAll": false,
        "NavNum": 1,
        "bDescPageNumbering": false,
        "add_anchor": "",
        "nPageWindow": WINDOW,
        "bSavePage": false,
        "sUrlPath": path,
        "NavQueryString": query,
        "sUrlPathParams": params,
        "nStartPage": start,
        "nEndPage": end,
        "NavFirstRecordShow": first,
        "NavLastRecordShow": last,
    });
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// A page address ready for an attribute: the first one has no `PAGEN_1`.
pub fn page_url(result: &Map<String, Value>, page: u64) -> String {
    let path = result["sUrlPath"].as_str().unwrap_or_default();
    let query = result["NavQueryString"].as_str().unwrap_or_default();
    match (page, query.is_empty()) {
        (1, true) => path.to_owned(),
        (1, false) => format!("{path}?{query}"),
        (n, _) => {
            let params = result["sUrlPathParams"].as_str().unwrap_or_default();
            format!("{params}PAGEN_1={n}")
        }
    }
}

/// Navigation HTML; with one page it is empty unless "always show" is set.
pub fn html(result: &Map<String, Value>) -> String {
    let num = |key: &str| result[key].as_u64().unwrap_or(0);
    let (pages, page) = (num("NavPageCount"), num("NavPageNomer"));
    let always = result["NavShowAlways"].as_bool().unwrap_or(false);
    if pages < 2 && !always {
        return String::new();
    }
    let link = |n: u64, text: &str| {
        format!(
            "<a class=\"bx-pager-link\" href=\"{}\">{text}</a>",
            page_url(result, n)
        )
    };
    let mut out = String::from("<nav class=\"bx-pager\">");
    let title = result["NavTitle"].as_str().unwrap_or_default();
    if !title.is_empty() {
        out.push_str(&format!(
            "<span class=\"bx-pager-title\">{}</span>",
            escape_std(title)
        ));
    }
    if page > 1 {
        out.push_str(&link(page - 1, "&larr;"));
    }
    for n in num("nStartPage")..=num("nEndPage") {
        if n == page {
            out.push_str(&format!("<span class=\"bx-pager-current\">{n}</span>"));
        } else {
            out.push_str(&link(n, &n.to_string()));
        }
    }
    if page < pages {
        out.push_str(&link(page + 1, "&rarr;"));
    }
    out.push_str("</nav>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_number_from_query() {
        assert_eq!(page_from_query("utm=x&PAGEN_1=4"), 4);
        assert_eq!(page_from_query("PAGEN_1=0"), 1);
        assert_eq!(page_from_query("PAGEN_1=x"), 1);
    }

    #[test]
    fn pager_html_is_escaped() {
        let nav = Nav {
            title: "<b>",
            show_always: false,
            record_count: 30,
            page_size: 10,
            page: 2,
            path: "/news/",
            query: "q=\"x\"&PAGEN_1=2",
        };
        let out = html(&result(&nav));
        assert!(out.contains("&lt;b&gt;"), "{out}");
        assert!(
            out.contains("href=\"/news/?q=&quot;x&quot;&PAGEN_1=3\""),
            "{out}"
        );
    }

    /// `system.pagenavigation` cases from `template-data.json`.
    #[test]
    fn matches_reference() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/compat/template-data.json"
        );
        let all: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let fx = &all["components"]["system.pagenavigation"];
        let want = fx["result"].as_object().unwrap();
        let request = fx["request"].as_str().unwrap();
        let (path, query) = request.split_once('?').unwrap();
        let got = result(&Nav {
            title: fx["params"]["NAV_TITLE"].as_str().unwrap(),
            show_always: false,
            record_count: want["NavRecordCount"].as_u64().unwrap(),
            page_size: want["NavPageSize"].as_u64().unwrap(),
            page: page_from_query(query),
            path,
            query,
        });
        assert_eq!(&got, want);
        for case in fx["window_cases"].as_array().unwrap() {
            let n = |k: &str| case[k].as_u64().unwrap();
            assert_eq!(
                window(n("page"), n("pages")),
                (n("start"), n("end")),
                "{case}"
            );
        }
        let links = &fx["links"];
        assert_eq!(page_url(&got, 1), links["page_1"]);
        assert_eq!(page_url(&got, 5), links["page_5"]);
    }

    /// Service parameters and the session do not carry over to page addresses.
    #[test]
    fn system_params_dropped() {
        assert_eq!(
            rest_query("a=1&PHPSESSID=x&pagen_1=2&Clear_Cache=Y&sessid=s&b=2"),
            "a=1&b=2"
        );
        assert_eq!(window(1, 0), (1, 0));
        assert_eq!(window(1, 1), (1, 1));
    }
}
