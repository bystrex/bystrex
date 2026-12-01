//! Parsing the response for `migrate verify`: `title`, `h1`, `description`, `canonical`,
//! addresses from `sitemap.xml` and the HTML report `data/migration-report.html`.

use crate::verify::{Check, VerifyReport};

/// Basic HTML entities: exported values are compared with the text.
fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#34;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&#x2f;", "/")
        .replace("&nbsp;", "\u{a0}")
        .replace("&amp;", "&")
}

fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// The text of the first `<tag …>…</tag>` element without nested markup.
fn element(html: &str, tag: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let open = format!("<{tag}");
    let mut from = 0;
    while let Some(at) = lower[from..].find(&open).map(|i| i + from) {
        let after = lower.as_bytes().get(at + open.len()).copied();
        if matches!(after, Some(b'>' | b' ' | b'\t' | b'\n' | b'\r')) {
            let start = at + lower[at..].find('>')? + 1;
            let end = start + lower[start..].find(&format!("</{tag}>"))?;
            return Some(unescape(strip_tags(&html[start..end]).trim()));
        }
        from = at + open.len();
    }
    None
}

/// The value of attribute `name` of the tag that starts in `tag`.
fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find(name).map(|i| i + from) {
        let before = lower[..at].chars().last();
        let rest = lower[at + name.len()..].trim_start();
        if matches!(before, Some(' ' | '\t' | '\n')) && rest.starts_with('=') {
            let offset = tag.len() - rest.len() + 1;
            let value = tag[offset..].trim_start();
            let quote = value.chars().next()?;
            return Some(if quote == '"' || quote == '\'' {
                let body = &value[1..];
                unescape(&body[..body.find(quote)?])
            } else {
                let end = value.find([' ', '>', '/']).unwrap_or(value.len());
                unescape(&value[..end])
            });
        }
        from = at + name.len();
    }
    None
}

/// The document's `<tag …>` tags, for `meta` and `link`.
fn tags<'a>(html: &'a str, tag: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    let open = format!("<{tag} ");
    let lower = html.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = lower[from..].find(&open).map(|i| i + from) {
        let Some(end) = lower[at..].find('>') else {
            break;
        };
        out.push(&html[at..at + end + 1]);
        from = at + end + 1;
    }
    out.into_iter()
}

pub fn title(html: &str) -> Option<String> {
    element(html, "title")
}

pub fn h1(html: &str) -> Option<String> {
    element(html, "h1")
}

pub fn meta_description(html: &str) -> Option<String> {
    meta(html, "description")
}

/// `content` of the first `<meta name="...">` with that name.
pub fn meta(html: &str, name: &str) -> Option<String> {
    tags(html, "meta")
        .find(|t| attr(t, "name").is_some_and(|n| n.eq_ignore_ascii_case(name)))
        .and_then(|t| attr(t, "content"))
}

pub fn canonical(html: &str) -> Option<String> {
    tags(html, "link")
        .find(|t| attr(t, "rel").is_some_and(|r| r.eq_ignore_ascii_case("canonical")))
        .and_then(|t| attr(t, "href"))
}

/// `<loc>` addresses from `sitemap.xml`: the path with the query string, without the host.
pub fn sitemap_paths(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(at) = rest.find("<loc>") {
        rest = &rest[at + 5..];
        let Some(end) = rest.find("</loc>") else {
            break;
        };
        let url = unescape(rest[..end].trim());
        rest = &rest[end..];
        let path = match url.split_once("://") {
            Some((_, tail)) => match tail.find('/') {
                Some(i) => tail[i..].to_owned(),
                None => "/".to_owned(),
            },
            None if url.starts_with('/') => url,
            None => continue,
        };
        let path = path.split('#').next().unwrap_or_default().to_owned();
        if !out.contains(&path) {
            out.push(path);
        }
    }
    out
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn row(check: &Check) -> String {
    let verdict = if check.lost {
        "lost"
    } else if check.problems.is_empty() {
        "ok"
    } else {
        "mismatch"
    };
    let target = check
        .final_path
        .as_deref()
        .map(|p| format!(" → {}", esc(p)))
        .unwrap_or_default();
    format!(
        "<tr class=\"{cls}\"><td><code>{path}</code>{target}</td><td>{source:?}</td>\
         <td>{status} / {fin}</td><td>{verdict}</td><td>{problems}</td></tr>\n",
        cls = if check.lost { "lost" } else { "" },
        path = esc(&check.path),
        source = check.source,
        status = check.status,
        fin = check.final_status,
        problems = esc(&check.problems.join("; ")),
    )
}

/// The report for a human; all values are escaped, there are no external resources.
pub fn report_html(report: &VerifyReport) -> String {
    let mut rows: Vec<&Check> = report.checks.iter().collect();
    // Lost ones first, then mismatches.
    rows.sort_by_key(|c| (!c.lost, c.problems.is_empty()));
    let body: String = rows.into_iter().map(row).collect();
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <title>Migration check</title><style>body{{font:14px system-ui;margin:2em}}\
         table{{border-collapse:collapse}}td,th{{border:1px solid #ccc;padding:4px 8px;\
         text-align:left}}.lost{{background:#fde8e8}}</style></head><body>\
         <h1>Migration check</h1><p>Addresses checked: {checked}; lost: {lost}; \
         with mismatches: {mismatched}; inactive skipped: {skipped}.</p>\
         <table><tr><th>Address</th><th>From</th><th>Code</th><th>Result</th><th>Notes</th></tr>\n\
         {body}</table></body></html>\n",
        checked = report.checked,
        lost = report.lost,
        mismatched = report.mismatched,
        skipped = report.skipped,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_seo_tags() {
        let html = "<html><head><TITLE>Sale &amp; discounts</TITLE>\
            <meta charset=\"utf-8\"><meta name=\"description\" content=\"About the &quot;promotion&quot;\">\
            <link rel=\"stylesheet\" href=\"/a.css\"><link rel='canonical' href='https://x.test/n/'>\
            </head><body><header><h1x>no</h1x></header><h1 class=\"t\">Heading <span>2026</span></h1>";
        assert_eq!(title(html).as_deref(), Some("Sale & discounts"));
        assert_eq!(
            meta_description(html).as_deref(),
            Some("About the \"promotion\"")
        );
        assert_eq!(canonical(html).as_deref(), Some("https://x.test/n/"));
        assert_eq!(h1(html).as_deref(), Some("Heading 2026"));
        assert_eq!(h1("<p>no</p>"), None);
    }

    #[test]
    fn sitemap_paths_keep_query_drop_host() {
        let xml = "<urlset><url><loc>https://old.test/news/?ID=1&amp;x=2</loc></url>\
                   <url><loc> https://old.test </loc></url><url><loc>/a/#top</loc></url>\
                   <url><loc>https://old.test/news/?ID=1&amp;x=2</loc></url></urlset>";
        assert_eq!(sitemap_paths(xml), vec!["/news/?ID=1&x=2", "/", "/a/"]);
    }
}
