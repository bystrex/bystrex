//! Exporter protocol client: fetching the export from a site.
//!
//! Exporter responses are untrusted input: each response size is limited,
//! redirects are not followed (the token does not go to another host), the token
//! is sent only in a header, and the address must be `https` except for this machine.

use std::path::Path;
use std::time::Duration;

use anyhow::{bail, ensure, Context};
use reqwest::header::HeaderMap;
use reqwest::{Client, Method, StatusCode, Url};
use serde_json::Value as Json;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

/// The manifest is a small document.
const MANIFEST_LIMIT: u64 = 1024 * 1024;
/// One batch of records.
pub const RECORDS_LIMIT: u64 = 64 * 1024 * 1024;
/// One uploaded file.
pub const MEDIA_LIMIT: u64 = 2 * 1024 * 1024 * 1024;
const SITEMAP_LIMIT: u64 = 64 * 1024 * 1024;
/// Response header with the next batch number; no header means the records are done.
pub const NEXT_HEADER: &str = "x-bystrex-next";
/// `step=changes` response header: the log number to ask from next.
pub const CURSOR_HEADER: &str = "x-bystrex-cursor";

/// A `409` response to `step=changes`: the previous site keeps no log or has lost
/// a change; there is nothing to sync from, a full migration is needed.
#[derive(Debug)]
pub struct JournalLost;

impl std::fmt::Display for JournalLost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the change log on the old site is broken")
    }
}

impl std::error::Error for JournalLost {}

/// A batch of changes: `.ndjson` lines, the cursor and whether there is more.
pub struct Changes {
    pub body: Vec<u8>,
    pub cursor: u64,
    pub more: bool,
}

pub struct Exporter {
    client: Client,
    endpoint: Url,
    origin: Url,
    token: String,
}

fn loopback(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Entry point of the `bystrex.migrate` export module from the Bitrix site root.
pub const EXPORT_PATH: &str = "bitrix/tools/bystrex.migrate/export.php";

/// Exporter address: `https://old.example` →
/// `https://old.example/bitrix/tools/bystrex.migrate/export.php`; an address
/// that already ends with `.php` is used as is.
pub fn endpoint(url: &str) -> anyhow::Result<(Url, Url)> {
    let mut parsed = Url::parse(url.trim()).with_context(|| format!("invalid address {url:?}"))?;
    match parsed.scheme() {
        "https" => {}
        "http" if loopback(&parsed) => {}
        "http" => bail!("the old site's address must start with https://: the token cannot be sent in plain text"),
        other => bail!("scheme {other}: an https:// address is required"),
    }
    ensure!(
        parsed.username().is_empty() && parsed.password().is_none(),
        "no login and password in the address: the exporter opens by token"
    );
    ensure!(parsed.host().is_some(), "no host in the address");
    parsed.set_query(None);
    parsed.set_fragment(None);
    let mut origin = parsed.clone();
    origin.set_path("/");
    if !parsed.path().ends_with(".php") {
        let path = format!("{}/{EXPORT_PATH}", parsed.path().trim_end_matches('/'));
        parsed.set_path(&path);
    }
    Ok((parsed, origin))
}

/// The whole response body, but no more than `limit` bytes.
async fn body(mut response: reqwest::Response, limit: u64, what: &str) -> anyhow::Result<Vec<u8>> {
    if response.content_length().is_some_and(|n| n > limit) {
        bail!("{what}: response larger than {limit} bytes");
    }
    let mut out = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            (out.len() + chunk.len()) as u64 <= limit,
            "{what}: response larger than {limit} bytes"
        );
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

impl Exporter {
    pub fn new(url: &str, token: &str) -> anyhow::Result<Self> {
        let (endpoint, origin) = endpoint(url)?;
        let token = token.trim();
        ensure!(
            !token.is_empty() && token.bytes().all(|b| b.is_ascii_graphic()),
            "the token is empty or contains invalid characters"
        );
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .https_only(!loopback(&endpoint))
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(120))
            .user_agent(concat!("bystrex-migrate/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            client,
            endpoint,
            origin,
            token: token.to_owned(),
        })
    }

    pub fn endpoint(&self) -> &Url {
        &self.endpoint
    }

    pub fn origin(&self) -> &Url {
        &self.origin
    }

    async fn call(
        &self,
        method: Method,
        query: &[(&str, String)],
    ) -> anyhow::Result<reqwest::Response> {
        let step = query.first().map(|(_, v)| v.as_str()).unwrap_or_default();
        let response = self
            .client
            .request(method, self.endpoint.clone())
            .query(query)
            .bearer_auth(&self.token)
            .send()
            .await
            .with_context(|| format!("exporter {} did not respond", self.endpoint))?;
        let status = response.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            bail!("the exporter rejected the token: get a new one on the \"Bystrex migration\" page in the old site's admin");
        }
        if status.is_redirection() {
            bail!(
                "the exporter responded with a redirect ({status}); specify the final exporter address (…/export.php)"
            );
        }
        if status == StatusCode::CONFLICT && step == "changes" {
            return Err(JournalLost.into());
        }
        ensure!(
            status.is_success(),
            "exporter, step {step}: response {status}"
        );
        Ok(response)
    }

    pub async fn manifest(&self) -> anyhow::Result<Json> {
        let response = self
            .call(Method::GET, &[("step", "manifest".into())])
            .await?;
        let bytes = body(response, MANIFEST_LIMIT, "manifest").await?;
        let manifest: Json = serde_json::from_slice(&bytes).context("the manifest is not JSON")?;
        ensure!(
            manifest.get("format").and_then(Json::as_u64) == Some(1),
            "the exporter outputs format {}, the core accepts 1",
            manifest.get("format").unwrap_or(&Json::Null)
        );
        Ok(manifest)
    }

    /// A batch of records starting at `offset` and the next batch number.
    pub async fn records(&self, offset: u64) -> anyhow::Result<(Vec<u8>, Option<u64>)> {
        let response = self
            .call(
                Method::GET,
                &[("step", "records".into()), ("offset", offset.to_string())],
            )
            .await?;
        let next = next(response.headers(), offset)?;
        Ok((body(response, RECORDS_LIMIT, "records").await?, next))
    }

    /// Changes after log number `after`. The cursor never goes back, and if there
    /// are more changes it must advance, otherwise the sync would loop.
    pub async fn changes(&self, after: u64) -> anyhow::Result<Changes> {
        let response = self
            .call(
                Method::GET,
                &[("step", "changes".into()), ("after", after.to_string())],
            )
            .await?;
        let cursor: u64 = response
            .headers()
            .get(CURSOR_HEADER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse().ok())
            .context("missing or invalid X-Bystrex-Cursor header")?;
        ensure!(
            cursor >= after,
            "the exporter moved the log cursor back ({cursor} < {after})"
        );
        let more = next(response.headers(), after)?.is_some();
        ensure!(
            !more || cursor > after,
            "the exporter did not advance the log cursor ({cursor})"
        );
        let body = body(response, RECORDS_LIMIT, "changes").await?;
        Ok(Changes { body, cursor, more })
    }

    /// Downloads file `id` to `to`; returns the size and SHA-256.
    pub async fn media(&self, id: i64, to: &Path) -> anyhow::Result<(u64, String)> {
        let query = [("step", "media".into()), ("id", id.to_string())];
        self.download(&query, &format!("file {id}"), to).await
    }

    /// A file referenced from texts, by path and exporter signature (`step=file`).
    pub async fn file(&self, path: &str, sign: &str, to: &Path) -> anyhow::Result<(u64, String)> {
        let query = [
            ("step", "file".into()),
            ("path", path.to_owned()),
            ("sign", sign.to_owned()),
        ];
        self.download(&query, &format!("file {path:?}"), to).await
    }

    async fn download(
        &self,
        query: &[(&str, String)],
        what: &str,
        to: &Path,
    ) -> anyhow::Result<(u64, String)> {
        let mut response = self.call(Method::GET, query).await?;
        let mut file = tokio::fs::File::create(to)
            .await
            .with_context(|| format!("could not create {}", to.display()))?;
        let (mut size, mut hash) = (0u64, Sha256::new());
        while let Some(chunk) = response.chunk().await? {
            size += chunk.len() as u64;
            ensure!(
                size <= MEDIA_LIMIT,
                "{what} is larger than {MEDIA_LIMIT} bytes"
            );
            hash.update(&chunk);
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        Ok((size, hex(&hash.finalize())))
    }

    /// The export is finished: the exporter deletes the token and itself.
    pub async fn done(&self) -> anyhow::Result<()> {
        self.call(Method::POST, &[("step", "done".into())])
            .await
            .map(|_| ())
    }

    /// `sitemap.xml` of the previous site, if any. The token is not sent.
    pub async fn sitemap(&self) -> Option<Vec<u8>> {
        let url = self.origin.join("sitemap.xml").ok()?;
        let response = self.client.get(url).send().await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        body(response, SITEMAP_LIMIT, "sitemap.xml").await.ok()
    }
}

/// The next batch must be after the current one, otherwise the exporter would loop the export.
fn next(headers: &HeaderMap, offset: u64) -> anyhow::Result<Option<u64>> {
    let Some(value) = headers.get(NEXT_HEADER) else {
        return Ok(None);
    };
    let next: u64 = value
        .to_str()
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .context("invalid X-Bystrex-Next header")?;
    ensure!(
        next > offset,
        "the exporter returned a previous batch ({next} ≤ {offset})"
    );
    Ok(Some(next))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::endpoint;

    #[test]
    fn only_https_or_this_machine() {
        let ok = |u: &str| endpoint(u).map(|(e, _)| e.to_string()).unwrap_or_default();
        assert_eq!(
            ok("https://old.test"),
            "https://old.test/bitrix/tools/bystrex.migrate/export.php"
        );
        // Bitrix in a subfolder: the module entry point is relative to it.
        assert_eq!(
            ok("https://old.test/site/?a=1#x"),
            "https://old.test/site/bitrix/tools/bystrex.migrate/export.php"
        );
        assert_eq!(
            ok("https://old.test/x/export.php"),
            "https://old.test/x/export.php"
        );
        assert_eq!(
            ok("http://127.0.0.1:9/"),
            "http://127.0.0.1:9/bitrix/tools/bystrex.migrate/export.php"
        );
        assert!(endpoint("http://old.test").is_err());
        assert!(endpoint("https://user:pw@old.test").is_err());
        assert!(endpoint("file:///etc/passwd").is_err());
        assert!(endpoint("ftp://old.test").is_err());
    }
}
