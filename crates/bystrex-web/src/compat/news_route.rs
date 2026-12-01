//! Address parsing of the complex `news` component: which template page is shown and with which
//! variables. In SEF mode the path after `SEF_FOLDER` is matched against
//! `SEF_URL_TEMPLATES`; without SEF the page is chosen by request parameters.

use bystrex_core::compat::text::escape_std;
use serde_json::{json, Map, Value};

/// Template pages and default addresses, in matching order.
pub const PAGES: &[(&str, &str)] = &[
    ("news", ""),
    ("search", "search/"),
    ("rss", "rss/"),
    ("rss_section", "#SECTION_ID#/rss/"),
    ("detail", "#ELEMENT_ID#/"),
    ("section", ""),
];

/// Variables that are always present (empty if the address lacks them).
const VARIABLES: &[&str] = &["ELEMENT_ID", "ELEMENT_CODE", "SECTION_ID", "SECTION_CODE"];
/// "Greedy" variables: they match several path segments.
const GREEDY: &[&str] = &["SECTION_CODE_PATH", "SMART_FILTER_PATH"];
/// Limits on path length and segment count: backtracking stays cheap.
const MAX_PATH: usize = 2048;
const MAX_SEGMENTS: usize = 32;

/// The parse result: the template page and the complex component's `arResult`.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    /// The template page; `None` means the address matched no template.
    pub page: Option<&'static str>,
    /// Candidates, if the address matched several templates (element or section).
    pub candidates: Vec<(&'static str, Map<String, Value>)>,
    pub folder: String,
    pub url_templates: Map<String, Value>,
    pub variables: Map<String, Value>,
    pub aliases: Map<String, Value>,
}

impl Route {
    /// The component's `arResult`: `FOLDER`, `URL_TEMPLATES`, `VARIABLES`, `ALIASES`.
    pub fn result(&self) -> Value {
        json!({
            "FOLDER": self.folder,
            "URL_TEMPLATES": self.url_templates,
            "VARIABLES": self.variables,
            "ALIASES": self.aliases,
        })
    }

    /// Choice by the database (`exists[i]` says whether candidate `i` has a record): of
    /// several matching templates, an existing element first, then
    /// an existing section, then any existing one. No record means no
    /// address either (Bitrix shows the list with code 200).
    pub fn settle(&mut self, exists: &[bool]) {
        if self.candidates.is_empty() {
            return;
        }
        let found = |want: Option<&str>| {
            self.candidates
                .iter()
                .zip(exists)
                .position(|((page, _), found)| *found && want.is_none_or(|w| *page == w))
        };
        let pick = found(Some("detail"))
            .or_else(|| found(Some("section")))
            .or_else(|| found(None));
        match pick {
            Some(index) => self.choose(index),
            None => {
                self.page = None;
                self.variables = with_defaults(Map::new());
            }
        }
    }

    /// Picks a candidate by number.
    pub fn choose(&mut self, index: usize) {
        if let Some((page, vars)) = self.candidates.get(index).cloned() {
            self.page = Some(page);
            self.variables = with_defaults(vars);
        }
    }
}

fn text(params: &Map<String, Value>, key: &str) -> String {
    match params.get(key) {
        Some(Value::String(s)) => s.trim().to_owned(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn with_defaults(mut vars: Map<String, Value>) -> Map<String, Value> {
    for key in VARIABLES {
        vars.entry(*key).or_insert_with(|| json!(""));
    }
    vars
}

/// The SEF folder: a site path with slashes on both ends, without `..` and `//`.
pub fn sef_folder(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let ok = raw.starts_with('/')
        && raw.len() <= 512
        && !raw.contains("//")
        && !raw.contains(['\\', '?', '#', '<', '>', '"', '\'', '&'])
        && !raw.chars().any(char::is_control)
        && !raw.split('/').any(|s| s == ".." || s == ".");
    ok.then(|| {
        if raw.ends_with('/') {
            raw.to_owned()
        } else {
            format!("{raw}/")
        }
    })
}

/// Parses the request `path` + `query` for a component with parameters `params`.
pub fn route(params: &Map<String, Value>, path: &str, query: &[(String, String)]) -> Route {
    if text(params, "SEF_MODE").eq_ignore_ascii_case("Y") {
        if let Some(folder) = sef_folder(&text(params, "SEF_FOLDER")) {
            return sef(params, &folder, path);
        }
    }
    plain(params, path, query)
}

fn sef(params: &Map<String, Value>, folder: &str, path: &str) -> Route {
    let given = match params.get("SEF_URL_TEMPLATES") {
        Some(Value::Object(map)) => map.clone(),
        _ => Map::new(),
    };
    let mut templates = Map::new();
    let on = |key: &str| text(params, key).eq_ignore_ascii_case("Y");
    let (search, rss) = (on("USE_SEARCH"), on("USE_RSS"));
    for (page, default) in PAGES {
        // Search and RSS are off: there are no templates for them; `search` stays empty.
        if *page == "search" && !search {
            templates.insert((*page).to_owned(), json!(""));
            continue;
        }
        if page.starts_with("rss") && !rss {
            continue;
        }
        let value = given
            .get(*page)
            .and_then(Value::as_str)
            .map_or(*default, str::trim);
        templates.insert((*page).to_owned(), json!(value));
    }
    let mut route = Route {
        page: None,
        candidates: Vec::new(),
        folder: folder.to_owned(),
        url_templates: templates.clone(),
        variables: with_defaults(Map::new()),
        aliases: Map::new(),
    };
    let Some(rel) = path.strip_prefix(folder) else {
        // The page is opened outside its folder: the list is shown.
        route.page = Some("news");
        return route;
    };
    let rel = rel.strip_suffix("index.php").unwrap_or(rel);
    if rel.len() > MAX_PATH || rel.split('/').count() > MAX_SEGMENTS {
        return route;
    }
    // Templates without variables, then with variables, then with "greedy" ones.
    let mut order: Vec<(usize, &'static str, String)> = PAGES
        .iter()
        .filter_map(|(page, _)| Some((*page, templates.get(*page)?.as_str()?.to_owned())))
        .map(|(page, t)| {
            let class = if !t.contains('#') {
                0
            } else if GREEDY.iter().any(|g| t.contains(&format!("#{g}#"))) {
                2
            } else {
                1
            };
            (class, page, t)
        })
        .collect();
    order.sort_by_key(|(class, _, _)| *class);
    for (_, page, template) in order {
        // A page template may carry a query (`compare.php?action=…`): the path is compared.
        let template = template.split('?').next().unwrap_or_default();
        if template.is_empty() && page != "news" {
            continue;
        }
        if let Some(vars) = matches(template, rel) {
            route.candidates.push((page, vars));
        }
    }
    if route.candidates.is_empty() && rel.is_empty() {
        route.page = Some("news");
    } else {
        route.choose(0);
    }
    route
}

/// Variables of template `template`, if path `rel` matches it.
fn matches(template: &str, rel: &str) -> Option<Map<String, Value>> {
    let parts = tokens(template);
    let mut vars = Vec::new();
    if !walk(&parts, rel, &mut vars) {
        return None;
    }
    let mut out = Map::new();
    for (name, value) in vars {
        if name == "SECTION_CODE_PATH" {
            let last = value.rsplit('/').next().unwrap_or_default().to_owned();
            out.insert("SECTION_CODE".into(), json!(last));
        }
        out.insert(name, json!(value));
    }
    Some(out)
}

enum Token<'a> {
    Text(&'a str),
    Var(&'a str),
}

fn tokens(template: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut rest = template;
    while let Some(start) = rest.find('#') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('#') else { break };
        let name = &after[..end];
        let valid = !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        if !valid {
            out.push(Token::Text(&rest[..start + 1]));
            rest = after;
            continue;
        }
        if start > 0 {
            out.push(Token::Text(&rest[..start]));
        }
        out.push(Token::Var(name));
        rest = &after[end + 1..];
    }
    if !rest.is_empty() {
        out.push(Token::Text(rest));
    }
    out
}

/// A variable value from the address, without markup characters: it goes into
/// `arResult`, which the template outputs without escaping.
fn clean(value: &str) -> bool {
    !value.is_empty()
        && !value.contains(['<', '>', '"', '\'', '&', '\\'])
        && !value.chars().any(char::is_control)
        && !value
            .split('/')
            .any(|s| s.is_empty() || s == ".." || s == ".")
}

fn walk(parts: &[Token<'_>], rest: &str, vars: &mut Vec<(String, String)>) -> bool {
    let Some((first, tail)) = parts.split_first() else {
        return rest.is_empty();
    };
    match first {
        Token::Text(t) => rest
            .strip_prefix(t)
            .is_some_and(|after| walk(tail, after, vars)),
        Token::Var(name) => {
            let greedy = GREEDY.contains(name);
            // Candidate lengths: to the end of the segment or, for a "greedy" one, to any `/`.
            let mut ends: Vec<usize> = rest
                .char_indices()
                .filter(|(_, c)| *c == '/')
                .map(|(i, _)| i)
                .chain([rest.len()])
                .collect();
            if !greedy {
                ends.truncate(1);
            } else {
                ends.reverse();
            }
            for end in ends {
                let value = &rest[..end];
                if !clean(value) {
                    continue;
                }
                vars.push(((*name).to_owned(), value.to_owned()));
                if walk(tail, &rest[end..], vars) {
                    return true;
                }
                vars.pop();
            }
            false
        }
    }
}

/// Without SEF: the page by request parameters, taking `VARIABLE_ALIASES` into account.
fn plain(params: &Map<String, Value>, path: &str, query: &[(String, String)]) -> Route {
    let given = match params.get("VARIABLE_ALIASES") {
        Some(Value::Object(map)) => map.clone(),
        _ => Map::new(),
    };
    let mut aliases = Map::new();
    for key in ["SECTION_ID", "ELEMENT_ID"] {
        let alias = given
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|a| !a.is_empty() && a.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(key);
        aliases.insert(key.to_owned(), json!(alias));
    }
    let get = |name: &str| {
        query
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.trim().to_owned())
            .filter(|v| clean(v) && !v.contains('/'))
    };
    let alias = |key: &str| aliases[key].as_str().unwrap_or(key).to_owned();
    let mut vars = Map::new();
    for (key, name) in [
        ("ELEMENT_ID", alias("ELEMENT_ID")),
        ("SECTION_ID", alias("SECTION_ID")),
        ("ELEMENT_CODE", "ELEMENT_CODE".to_owned()),
        ("SECTION_CODE", "SECTION_CODE".to_owned()),
    ] {
        if let Some(value) = get(&name) {
            vars.insert(key.to_owned(), json!(value));
        }
    }
    let has = |key: &str| vars.contains_key(key);
    let rss = text(params, "USE_RSS").eq_ignore_ascii_case("Y")
        && get("rss").is_some_and(|v| v.eq_ignore_ascii_case("y"));
    let search = text(params, "USE_SEARCH").eq_ignore_ascii_case("Y")
        && (query.iter().any(|(k, _)| k == "q" || k == "tags"));
    let page = if has("ELEMENT_ID") || has("ELEMENT_CODE") {
        "detail"
    } else if has("SECTION_ID") || has("SECTION_CODE") {
        if rss {
            "rss_section"
        } else {
            "section"
        }
    } else if search {
        "search"
    } else if rss {
        "rss"
    } else {
        "news"
    };
    let (section, element) = (alias("SECTION_ID"), alias("ELEMENT_ID"));
    let mut templates = Map::new();
    for (key, value) in [
        ("news", path.to_owned()),
        ("section", format!("{path}?{section}=#SECTION_ID#")),
        ("detail", format!("{path}?{element}=#ELEMENT_ID#")),
        ("search", path.to_owned()),
        ("rss", format!("{path}?rss=y")),
        (
            "rss_section",
            format!("{path}?{section}=#SECTION_ID#&rss=y"),
        ),
    ] {
        // `arResult` is output without escaping: the address is escaped beforehand.
        templates.insert(key.to_owned(), json!(escape_std(&value)));
    }
    Route {
        page: Some(page),
        candidates: Vec::new(),
        folder: String::new(),
        url_templates: templates,
        variables: with_defaults(vars),
        aliases,
    }
}

#[cfg(test)]
#[path = "news_route_tests.rs"]
mod tests;
