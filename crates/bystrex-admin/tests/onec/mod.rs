#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]
//! A 1C exchange client for tests: session, files, import, row counts.

use std::io::Write;

use crate::common::{repo, TestSite, PASSWORD};
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use base64::Engine;
use http_body_util::BodyExt;
use tower::ServiceExt;

pub const URL: &str = "/bitrix/admin/1c_exchange.php?type=catalog";
pub const CATALOG: &str = "osnovnoy_katalog_tovarov";

pub struct Answer {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub text: String,
}

pub async fn call(
    site: &TestSite,
    method: &str,
    uri: &str,
    headers: &[(&str, String)],
    body: Vec<u8>,
) -> Answer {
    let mut request = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        request = request.header(*name, value);
    }
    let router = bystrex_admin::router(site.state.clone()).unwrap();
    let response = router
        .oneshot(request.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let (status, headers) = (response.status(), response.headers().clone());
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = encoding_rs::WINDOWS_1251.decode(&bytes).0.into_owned();
    Answer {
        status,
        headers,
        text,
    }
}

pub fn basic(login: &str, password: &str) -> String {
    let pair = format!("{login}:{password}");
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(pair)
    )
}

/// A site with the catalog and exchange enabled and the `1c` administrator.
pub async fn site() -> TestSite {
    let site = TestSite::new().await;
    let config = site.root().join("bystrex.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    let text = text
        .replacen("catalog = false", "catalog = true", 1)
        .replacen("exchange_1c = false", "exchange_1c = true", 1);
    std::fs::write(&config, text).unwrap();
    site.state.reload().await.unwrap();
    site.user("1c", &[1]).await;
    site
}

pub async fn checkauth(site: &TestSite, login: &str, password: &str) -> Answer {
    let auth = vec![("authorization", basic(login, password))];
    call(
        site,
        "GET",
        &format!("{URL}&mode=checkauth"),
        &auth,
        Vec::new(),
    )
    .await
}

pub struct Exchange<'a> {
    site: &'a TestSite,
    pub cookie: String,
    pub sessid: String,
}

impl<'a> Exchange<'a> {
    pub async fn connect(site: &'a TestSite, login: &str) -> Self {
        let answer = checkauth(site, login, PASSWORD).await;
        assert_eq!(answer.status, StatusCode::OK);
        assert!(
            answer.headers.get("set-cookie").is_none(),
            "no cookie is set for the browser"
        );
        let lines: Vec<&str> = answer.text.lines().collect();
        assert_eq!(lines.len(), 5, "{}", answer.text);
        assert_eq!(lines[..2], ["success", "BYSTREX_1C"]);
        let sessid = lines[3].strip_prefix("sessid=").unwrap().to_owned();
        assert!(lines[4].starts_with("timestamp="));
        Self {
            site,
            cookie: format!("BYSTREX_1C={}", lines[2]),
            sessid,
        }
    }

    pub async fn send(&self, method: &str, query: &str, body: Vec<u8>) -> Answer {
        let uri = format!("{URL}&{query}&sessid={}", self.sessid);
        call(
            self.site,
            method,
            &uri,
            &[("cookie", self.cookie.clone())],
            body,
        )
        .await
    }

    pub async fn get(&self, query: &str) -> String {
        self.send("GET", query, Vec::new()).await.text
    }

    pub async fn file(&self, name: &str, data: &[u8]) -> String {
        self.send("POST", &format!("mode=file&filename={name}"), data.to_vec())
            .await
            .text
    }

    /// `import` to the end: `progress` repeats until the result arrives.
    pub async fn import(&self, name: &str) -> String {
        for _ in 0..30 {
            let text = self.get(&format!("mode=import&filename={name}")).await;
            if !text.starts_with("progress") {
                return text;
            }
        }
        panic!("import {name} did not finish");
    }

    /// A full export: catalog and offers.
    pub async fn full(&self, import: &[u8]) {
        assert_eq!(self.get("mode=init").await, "zip=yes\nfile_limit=1048576");
        // The file arrives in parts: the second is appended to the first.
        let (head, tail) = import.split_at(import.len() / 2);
        assert_eq!(self.file("import.xml", head).await, "success\n");
        assert_eq!(self.file("import.xml", tail).await, "success\n");
        assert_eq!(
            self.import("import.xml").await,
            "success\nImport completed successfully."
        );
        let offers = std::fs::read(repo().join("fixtures/1c/cml2/offers.xml")).unwrap();
        assert_eq!(self.file("offers.xml", &offers).await, "success\n");
        assert_eq!(
            self.import("offers.xml").await,
            "success\nImport completed successfully."
        );
        assert_eq!(
            self.get("mode=complete").await,
            "success\nFinishing the import"
        );
    }
}

pub fn import_xml() -> Vec<u8> {
    std::fs::read(repo().join("fixtures/1c/cml2/import.xml")).unwrap()
}

pub async fn count(site: &TestSite, sql: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
        .fetch_one(site.db.read())
        .await
        .unwrap()
}

pub async fn active(site: &TestSite, xml_id: &str) -> i64 {
    sqlx::query_scalar("SELECT active FROM elements WHERE xml_id = ?1")
        .bind(xml_id)
        .fetch_one(site.db.read())
        .await
        .unwrap()
}

pub async fn section_active(site: &TestSite, xml_id: &str) -> i64 {
    sqlx::query_scalar("SELECT active FROM sections WHERE xml_id = ?1")
        .bind(xml_id)
        .fetch_one(site.db.read())
        .await
        .unwrap()
}

pub const TABLES: &[&str] = &[
    "iblocks",
    "sections",
    "elements",
    "catalog_products",
    "catalog_price_types",
    "catalog_prices",
    "catalog_stores",
    "catalog_store_amounts",
];

pub async fn counts(site: &TestSite) -> Vec<i64> {
    let mut all = Vec::new();
    for table in TABLES {
        all.push(count(site, &format!("SELECT COUNT(*) FROM {table}")).await);
    }
    all
}

pub fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

pub const JPEG: &[u8] = &[
    0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1, 0, 0, 0xFF, 0xD9,
];

pub fn spools(site: &TestSite) -> usize {
    std::fs::read_dir(site.root().join("data"))
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("1c_files_")
        })
        .count()
}

/// IDs of elements found by site search.
/// Whether product `xml_id` is in the catalog list from the index (smart filter):
/// this is how listings see products after the exchange without `bystrex reindex`.
pub async fn listed(site: &TestSite, xml_id: &str) -> bool {
    let id: i64 = sqlx::query_scalar("SELECT id FROM elements WHERE xml_id = ?1")
        .bind(xml_id)
        .fetch_one(site.db.read())
        .await
        .unwrap();
    let current = site.state.site().await;
    let index = current.search.clone().expect("search index");
    let schema = current.project.iblock(CATALOG).expect("catalog schema");
    let filter = bystrex_core::filter::FilterSpec::default();
    let query = bystrex_search::ListQuery {
        schema,
        section: None,
        filter: &filter,
        offset: 0,
        limit: 100,
        now: bystrex_search::now(),
    };
    index.list(&query).unwrap().ids.contains(&id)
}
