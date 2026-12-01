//! Pages from files: `pages/about.html` or `.md` with front matter.
//!
//! ```text
//! ---
//! title: About us
//! keywords: company, history
//! property.not_show_nav_chain: Y
//! legacy_path: /about/index.php
//! ---
//! <h1>About us</h1>
//! ```
//!
//! `keywords`, `robots` and `property.<name>` are page properties, like
//! Bitrix `SetPageProperty`; what the page lacks is taken from sections
//! (`crate::page_dirs`).

use std::collections::BTreeMap;
use std::path::Path;

use serde::Serialize;

use crate::diag::Diagnostic;
use crate::project::{list_files, rel};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PageFormat {
    Html,
    Markdown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Page {
    /// Page address on the site: `/about/`.
    pub url: String,
    /// File relative to the project root: `pages/about.html`.
    pub file: String,
    pub format: PageFormat,
    pub title: Option<String>,
    pub description: Option<String>,
    pub legacy_path: Option<String>,
    /// Wrapper template; `page.html` by default.
    pub layout: Option<String>,
    /// Page properties with lowercase names: `keywords`, `robots`, custom ones.
    pub properties: BTreeMap<String, String>,
    pub body: String,
    /// How many file lines the front matter takes, for line numbers in errors.
    pub body_line_offset: u32,
}

pub const DEFAULT_PAGE_LAYOUT: &str = "page.html";

impl Page {
    pub fn layout(&self) -> &str {
        self.layout.as_deref().unwrap_or(DEFAULT_PAGE_LAYOUT)
    }
}

/// Page address by the file path inside `pages/` (separator `/`).
/// `index.html` → `/`, `about.md` → `/about/`, `company/team.html` → `/company/team/`.
pub fn url_for(rel_path: &str) -> Option<(String, PageFormat)> {
    let (stem, format) = if let Some(s) = rel_path.strip_suffix(".html") {
        (s, PageFormat::Html)
    } else {
        (rel_path.strip_suffix(".md")?, PageFormat::Markdown)
    };
    let stem = stem.strip_suffix("index").unwrap_or(stem);
    let stem = stem.trim_matches('/');
    let url = if stem.is_empty() {
        "/".to_owned()
    } else {
        format!("/{stem}/")
    };
    Some((url, format))
}

/// Parses a page file. The second value is findings with line numbers.
pub fn parse(rel_path: &str, text: &str) -> Option<(Page, Vec<(u32, String)>)> {
    let (url, format) = url_for(rel_path)?;
    let mut page = Page {
        url,
        file: format!("pages/{rel_path}"),
        format,
        title: None,
        description: None,
        legacy_path: None,
        layout: None,
        properties: BTreeMap::new(),
        body: String::new(),
        body_line_offset: 0,
    };
    let mut problems = Vec::new();
    let mut lines = text.split_inclusive('\n');
    let first = lines.next().unwrap_or("");
    if first.trim_end() != "---" {
        page.body = text.to_owned();
        return Some((page, problems));
    }
    let mut consumed = first.len();
    let mut line_no = 1u32;
    let mut closed = false;
    for line in lines {
        consumed += line.len();
        line_no += 1;
        let trimmed = line.trim();
        if trimmed == "---" {
            closed = true;
            break;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, value)) = trimmed.split_once(':') else {
            problems.push((
                line_no,
                format!("expected \"key: value\", got \"{trimmed}\""),
            ));
            continue;
        };
        let value = unquote(value.trim()).to_owned();
        match key.trim() {
            "title" => page.title = Some(value),
            "description" => page.description = Some(value),
            "legacy_path" => page.legacy_path = Some(value),
            "layout" => page.layout = Some(value),
            key => match property_key(key) {
                Some(name) => {
                    page.properties.insert(name, value);
                }
                None => problems.push((
                    line_no,
                    format!(
                        "unknown key \"{key}\"; allowed: title, description, keywords, \
                         robots, property.<name>, legacy_path, layout"
                    ),
                )),
            },
        }
    }
    if !closed {
        problems.clear();
        problems.push((1, "front matter is not closed with a --- line".to_owned()));
        page.body = text.to_owned();
        return Some((page, problems));
    }
    page.body = text[consumed..].to_owned();
    page.body_line_offset = line_no;
    Some((page, problems))
}

/// Page file text: front matter from the filled fields, then the body.
pub fn compose(page: &Page) -> String {
    let fields = [
        ("title", &page.title),
        ("description", &page.description),
        ("legacy_path", &page.legacy_path),
        ("layout", &page.layout),
    ];
    let fields = fields
        .into_iter()
        .filter_map(|(k, v)| Some((k.to_owned(), v.as_deref()?)));
    let properties = page.properties.iter().map(|(k, v)| {
        let key = if DIRECT.contains(&k.as_str()) {
            k.clone()
        } else {
            format!("property.{k}")
        };
        (key, v.as_str())
    });
    let mut head = String::new();
    for (key, value) in fields.chain(properties) {
        let value = value.replace(['\r', '\n'], " ");
        if value.trim().is_empty() {
            continue;
        }
        // Parsing would strip surrounding quotes or spaces, so such values are quoted.
        let quoted = value.trim() != value
            || value.starts_with(['"', '\'', '#'])
            || value.ends_with(['"', '\'']);
        if quoted {
            head.push_str(&format!("{key}: \"{value}\"\n"));
        } else {
            head.push_str(&format!("{key}: {value}\n"));
        }
    }
    if head.is_empty() && !page.body.starts_with("---") {
        return page.body.clone();
    }
    format!("---\n{head}---\n{}", page.body)
}

/// Properties written to front matter without `property.`.
const DIRECT: &[&str] = &["keywords", "robots"];

/// Front matter key → property name: `keywords`, `robots`, `property.<name>`.
fn property_key(key: &str) -> Option<String> {
    if DIRECT.contains(&key) {
        return Some(key.to_owned());
    }
    let name = crate::page_dirs::property_name(key.strip_prefix("property.")?)?;
    // `title` and `description` are page fields, not properties.
    (!matches!(name.as_str(), "title" | "description")).then_some(name)
}

/// Pages of project `root` from `pages/`; an address taken twice is a finding.
pub(crate) fn load(root: &Path, diags: &mut Vec<Diagnostic>) -> Vec<Page> {
    let dir = root.join("pages");
    let mut out: Vec<Page> = Vec::new();
    for path in list_files(&dir, &["html", "md"]) {
        let file = rel(&path, root);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => {
                diags.push(Diagnostic::error(
                    "BX401",
                    file,
                    format!("the file cannot be read: {e}"),
                ));
                continue;
            }
        };
        let Some((page, problems)) = parse(&rel(&path, &dir), &text) else {
            continue;
        };
        for (line, message) in problems {
            diags.push(Diagnostic::error("BX401", file.clone(), message).at_line(Some(line)));
        }
        if let Some(other) = out.iter().find(|p| p.url == page.url) {
            diags.push(Diagnostic::error(
                "BX402",
                file.clone(),
                format!(
                    "address {} is already taken by file {}",
                    page.url, other.file
                ),
            ));
            continue;
        }
        out.push(page);
    }
    out
}

fn unquote(value: &str) -> &str {
    for quote in ['"', '\''] {
        if value.len() >= 2 && value.starts_with(quote) && value.ends_with(quote) {
            return &value[1..value.len() - 1];
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_from_paths() {
        assert_eq!(url_for("index.html").unwrap().0, "/");
        assert_eq!(
            url_for("about.md").unwrap(),
            ("/about/".into(), PageFormat::Markdown)
        );
        assert_eq!(url_for("company/index.html").unwrap().0, "/company/");
        assert_eq!(url_for("company/team.html").unwrap().0, "/company/team/");
        assert!(url_for("notes.txt").is_none());
    }

    #[test]
    fn parses_front_matter() {
        let text =
            "---\ntitle: \"About the company\"\nlegacy_path: /about/index.php\n---\n<h1>Hello</h1>\n";
        let (page, problems) = parse("about.html", text).unwrap();
        assert!(problems.is_empty());
        assert_eq!(page.title.as_deref(), Some("About the company"));
        assert_eq!(page.legacy_path.as_deref(), Some("/about/index.php"));
        assert_eq!(page.body, "<h1>Hello</h1>\n");
        assert_eq!(page.body_line_offset, 4);
    }

    #[test]
    fn compose_roundtrip() {
        let (mut page, _) = parse("a.html", "<p>x</p>").unwrap();
        page.title = Some("Prices: 2026".into());
        page.description = Some(" indent".into());
        let text = compose(&page);
        let (back, problems) = parse("a.html", &text).unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(back.title.as_deref(), Some("Prices: 2026"));
        page.properties.insert("keywords".into(), "a, b".into());
        page.properties
            .insert("not_show_nav_chain".into(), "Y".into());
        let (back, problems) = parse("a.html", &compose(&page)).unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(back.properties, page.properties);
        // An unknown key and a bad property name are findings; `title` is never a property.
        let (_, problems) = parse(
            "a.html",
            "---\nkeyword: x\nproperty.a b: y\nproperty.title: z\n---\n",
        )
        .unwrap();
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert_eq!(back.description.as_deref(), Some(" indent"));
        assert_eq!(back.body, "<p>x</p>");
    }

    #[test]
    fn reports_unknown_keys_and_unclosed_block() {
        let (_, problems) = parse("a.html", "---\ntitel: x\n---\nbody").unwrap();
        assert_eq!(problems[0].0, 2);
        let (page, problems) = parse("a.html", "---\ntitle: x\nbody").unwrap();
        assert_eq!(problems.len(), 1);
        assert!(page.body.starts_with("---"));
    }
}
