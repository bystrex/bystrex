//! `bystrex migrate verify --old https://old.example`: the titles of every
//! page that opens are compared with the previous site live.
//!
//! The previous site is an untrusted source: only `http(s)` without credentials in
//! the address (requests carry no secrets), redirects only within its
//! host, responses up to 8 MB, and requests have timeouts.

use std::time::Duration;

use anyhow::{bail, ensure, Context};
use bystrex_web::probe::probe;
use bystrex_web::state::AppState;
use bystrex_web::verify::{Source, VerifyReport};
use bystrex_web::verify_html::{h1, meta_description, title};
use reqwest::{Client, Url};

const PAGE_LIMIT: usize = 8 * 1024 * 1024;
const MAX_HOPS: usize = 5;

/// How many pages were compared and how many the previous site did not serve.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Compared {
    pub pages: usize,
    pub unavailable: usize,
}

/// Root of the previous site: `https://old.example/`.
fn origin(old: &str) -> anyhow::Result<Url> {
    let mut url = Url::parse(old.trim()).with_context(|| format!("invalid address {old:?}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        bail!("the old site's address is http:// or https://");
    }
    ensure!(
        url.host_str().is_some() && url.username().is_empty() && url.password().is_none(),
        "the old site's address needs a host without login and password"
    );
    url.set_path("/");
    url.set_query(None);
    url.set_fragment(None);
    Ok(url)
}

fn client(origin: &Url) -> anyhow::Result<Client> {
    let host = origin.host_str().unwrap_or_default().to_owned();
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= MAX_HOPS || attempt.url().host_str() != Some(host.as_str()) {
            attempt.stop()
        } else {
            attempt.follow()
        }
    });
    Ok(Client::builder()
        .redirect(policy)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(60))
        .user_agent(concat!("bystrex-verify/", env!("CARGO_PKG_VERSION")))
        .build()?)
}

/// HTML of a previous site page; `None` means not 200 or it did not open.
async fn fetch(client: &Client, origin: &Url, path: &str) -> Option<String> {
    let url = Url::parse(&format!(
        "{}{}",
        origin.as_str().trim_end_matches('/'),
        path
    ))
    .ok()?;
    // `//other.host/…` in the path would send the request to another site.
    if url.host_str() != origin.host_str() || url.port() != origin.port() {
        return None;
    }
    let mut response = client.get(url).send().await.ok()?;
    if response.status() != reqwest::StatusCode::OK {
        return None;
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if body.len() + chunk.len() > PAGE_LIMIT {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    Some(String::from_utf8_lossy(&body).into_owned())
}

fn same(a: &str, b: &str) -> bool {
    let norm = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    norm(a) == norm(b)
}

/// Appends differences from the previous site to the report and recomputes the totals.
pub async fn compare(
    state: &AppState,
    old: &str,
    report: &mut VerifyReport,
) -> anyhow::Result<Compared> {
    let origin = origin(old)?;
    let client = client(&origin).context("client for the old site")?;
    let mut done = Compared::default();
    for check in report.checks.iter_mut() {
        if check.lost || check.source == Source::Redirect {
            continue;
        }
        let Some(before) = fetch(&client, &origin, &check.path).await else {
            done.unavailable += 1;
            continue;
        };
        let now = check.final_path.as_deref().unwrap_or(&check.path);
        let after = probe(state, now).await?.body;
        done.pages += 1;
        for (name, was, is) in [
            ("title", title(&before), title(&after)),
            ("h1", h1(&before), h1(&after)),
            (
                "description",
                meta_description(&before),
                meta_description(&after),
            ),
        ] {
            let Some(was) = was.filter(|w| !w.trim().is_empty()) else {
                continue;
            };
            let is = is.unwrap_or_default();
            if !same(&was, &is) {
                check
                    .problems
                    .push(format!("{name}: on the old site \"{was}\", here \"{is}\""));
            }
        }
    }
    report.mismatched = report
        .checks
        .iter()
        .filter(|c| !c.lost && !c.problems.is_empty())
        .count();
    Ok(done)
}
