//! `bystrex migrate verify`: every legacy address opens
//! on the new site with code 200 or a redirect to an existing page, and
//! `title`, `h1`, `description` and `keywords` match the exported values.
//!
//! Requests go through the same router as the server, without a network ([`crate::probe`]).

use serde::Serialize;

use crate::error::WebError;
use crate::probe::probe;
use crate::state::AppState;
use crate::verify_html::{canonical, h1, meta, meta_description, title};

/// How many redirects in a row the check follows before reporting a "loop".
const MAX_HOPS: usize = 5;

/// Where the legacy address comes from.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// `legacy_path` of a section or element.
    Legacy,
    /// `legacy_path` of a page from `pages/`.
    Page,
    /// A redirect rule.
    Redirect,
    /// The previous site's `sitemap.xml`.
    Sitemap,
}

/// What is expected from the address: the exported values, if any.
#[derive(Debug, Clone, Default)]
pub struct Expect {
    pub title: Option<String>,
    pub h1: Option<String>,
    pub description: Option<String>,
    pub keywords: Option<String>,
    /// The response must be a redirect (a redirect rule).
    pub redirect: bool,
}

/// A legacy address to check.
#[derive(Debug, Clone)]
pub struct Target {
    pub path: String,
    pub source: Source,
    pub expect: Expect,
}

/// The result for one address.
#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub path: String,
    pub source: Source,
    /// The first response code.
    pub status: u16,
    /// Where the redirects led, if there were any.
    pub final_path: Option<String>,
    pub final_status: u16,
    /// The address does not open: no 200 at the end of the chain.
    pub lost: bool,
    /// Opens, but differs from the export: title, h1, description.
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct VerifyReport {
    pub checked: usize,
    pub lost: usize,
    pub mismatched: usize,
    /// Addresses of inactive records: the previous site did not show them either.
    pub skipped: usize,
    pub checks: Vec<Check>,
    /// Prices compared with the export (`--export`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prices: Option<bystrex_db::catalog::verify_prices::PriceCheck>,
}

impl VerifyReport {
    pub fn ok(&self) -> bool {
        self.lost == 0 && self.prices.as_ref().is_none_or(|p| p.differing == 0)
    }
}

/// Legacy addresses from the database and `pages/`: `legacy_path` and redirect rules.
/// The second value is how many addresses were skipped (inactive records).
pub async fn targets(state: &AppState) -> Result<(Vec<Target>, usize), WebError> {
    let db = state.db();
    let mut out = Vec::new();
    let mut skipped = 0;
    for row in bystrex_db::paths::all_legacy(db).await? {
        if row.active == Some(false) {
            skipped += 1;
            continue;
        }
        out.push(Target {
            path: row.path,
            source: Source::Legacy,
            expect: Expect {
                title: row.seo_title,
                h1: row.seo_h1,
                description: row.seo_description,
                keywords: row.seo_keywords,
                redirect: false,
            },
        });
    }
    let site = state.site().await;
    for page in &site.project.pages {
        if let Some(path) = &page.legacy_path {
            out.push(Target {
                path: path.clone(),
                source: Source::Page,
                expect: Expect {
                    title: page.title.clone(),
                    description: page.description.clone(),
                    ..Expect::default()
                },
            });
        }
    }
    for rule in bystrex_db::paths::all_redirects(db).await? {
        out.push(Target {
            path: rule.from_path,
            source: Source::Redirect,
            expect: Expect {
                redirect: true,
                ..Expect::default()
            },
        });
    }
    Ok((out, skipped))
}

/// The address path on this site: `/a/?b`, and for a full address only if
/// the host matches `base_url`. `None` means the address leads to a foreign site.
pub fn local_path(location: &str, base_url: &str) -> Option<String> {
    if location.starts_with('/') && !location.starts_with("//") {
        return Some(location.to_owned());
    }
    let host = |url: &str| -> Option<String> {
        let rest = url.split_once("://")?.1;
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        Some(rest[..end].to_ascii_lowercase())
    };
    let (own, other) = (host(base_url)?, host(location)?);
    if own != other {
        return None;
    }
    let rest = location.split_once("://")?.1;
    Some(match rest.find(['/', '?']) {
        Some(i) if rest[i..].starts_with('/') => rest[i..].to_owned(),
        Some(i) => format!("/{}", &rest[i..]),
        None => "/".to_owned(),
    })
}

/// Comparison ignoring leading and trailing whitespace and repeated spaces inside.
fn same(want: &str, got: &str) -> bool {
    let norm = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    norm(want) == norm(got)
}

async fn check(state: &AppState, base_url: &str, target: Target) -> Result<Check, WebError> {
    let first = probe(state, &target.path).await?;
    let mut problems = Vec::new();
    let (mut reply, mut path, mut hops) = (first.clone(), None::<String>, 0);
    // A rule may lead to another site: that is not a loss and is not checked further.
    let mut external = false;
    while (300..400).contains(&reply.status) {
        let Some(location) = reply.location.as_deref() else {
            problems.push("redirect without an address".to_owned());
            break;
        };
        let Some(next) = local_path(location, base_url) else {
            if target.source == Source::Redirect {
                external = true;
            } else {
                problems.push(format!("redirect to another site: {location}"));
            }
            break;
        };
        hops += 1;
        if hops > MAX_HOPS {
            problems.push("redirect loop".to_owned());
            break;
        }
        reply = probe(state, &next).await?;
        path = Some(next);
    }
    let lost = !external && (reply.status != 200 || !problems.is_empty());
    if target.expect.redirect && path.is_none() && !external && !lost {
        problems.push("the redirect rule did not fire".to_owned());
    }
    if !lost && !external {
        let body = &reply.body;
        let pairs = [
            ("title", &target.expect.title, title(body)),
            ("h1", &target.expect.h1, h1(body)),
            (
                "description",
                &target.expect.description,
                meta_description(body),
            ),
            ("keywords", &target.expect.keywords, meta(body, "keywords")),
        ];
        for (name, want, got) in pairs {
            let Some(want) = want.as_deref().filter(|w| !w.trim().is_empty()) else {
                continue;
            };
            let got = got.unwrap_or_default();
            if !same(want, &got) {
                problems.push(format!("{name}: \"{got}\", expected \"{want}\""));
            }
        }
        // The legacy address answers itself: a search engine must see the new one in `canonical`.
        if path.is_none() && target.source != Source::Redirect && canonical(body).is_none() {
            problems.push(
                "no canonical: search engines will treat the address as a separate page".to_owned(),
            );
        }
    }
    Ok(Check {
        path: target.path,
        source: target.source,
        status: first.status,
        final_path: path,
        final_status: reply.status,
        lost,
        problems,
    })
}

/// Checks the addresses one by one (the same site, no network needed).
pub async fn verify(
    state: &AppState,
    targets: Vec<Target>,
    skipped: usize,
) -> Result<VerifyReport, WebError> {
    let base_url = state.site().await.project.config.site().base_url.clone();
    let mut checks = Vec::with_capacity(targets.len());
    for target in targets {
        checks.push(check(state, &base_url, target).await?);
    }
    let lost = checks.iter().filter(|c| c.lost).count();
    let mismatched = checks
        .iter()
        .filter(|c| !c.lost && !c.problems.is_empty())
        .count();
    Ok(VerifyReport {
        checked: checks.len(),
        lost,
        mismatched,
        skipped,
        checks,
        prices: None,
    })
}

#[cfg(test)]
mod tests {
    use super::local_path;

    #[test]
    fn only_own_host_is_local() {
        let base = "https://example.test";
        assert_eq!(local_path("/a/", base).as_deref(), Some("/a/"));
        assert_eq!(local_path("//evil.test/a/", base), None);
        assert_eq!(
            local_path("https://EXAMPLE.test/a/?b=1", base).as_deref(),
            Some("/a/?b=1")
        );
        assert_eq!(
            local_path("https://example.test", base).as_deref(),
            Some("/")
        );
        assert_eq!(local_path("https://example.test.evil/a/", base), None);
        assert_eq!(local_path("javascript:alert(1)", base), None);
    }
}
