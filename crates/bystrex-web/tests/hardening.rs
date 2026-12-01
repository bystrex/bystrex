#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Attacks the server must repel: HTML and SVG from uploads, template sources
//! through path encoding, HTTPS spoofing, a form from a sandbox,
//! a script in element text from an editor via an API key.

mod common;

use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode};
use bystrex_db::users::{Membership, UserInput};
use bystrex_db::{api_keys, groups, iblocks, users};
use bystrex_web::{router, AppState, Mode};
use common::TestSite;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

async fn send(state: &AppState, peer: &str, request: Request<Body>) -> (StatusCode, HeaderMap) {
    let mut request = request;
    let addr: SocketAddr = format!("{peer}:50000").parse().unwrap();
    request.extensions_mut().insert(ConnectInfo(addr));
    let response = router(state.clone()).oneshot(request).await.unwrap();
    (response.status(), response.headers().clone())
}

async fn fetch(state: &AppState, uri: &str) -> (StatusCode, HeaderMap) {
    let request = Request::get(uri).body(Body::empty()).unwrap();
    send(state, "198.51.100.1", request).await
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    headers
        .get(name)
        .map_or("", |v| v.to_str().unwrap_or_default())
}

#[tokio::test(flavor = "multi_thread")]
async fn uploads_never_run_as_pages() {
    let site = TestSite::new().await;
    let upload = site.root().join("data/upload/iblock");
    std::fs::create_dir_all(&upload).unwrap();
    let script = "<script>fetch('/bitrix/admin/')</script>";
    std::fs::write(upload.join("evil.html"), script).unwrap();
    std::fs::write(upload.join("logo.svg"), format!("<svg>{script}</svg>")).unwrap();
    std::fs::write(upload.join("photo.jpg"), script).unwrap();
    std::fs::write(upload.join("price.pdf"), "%PDF-1.4").unwrap();
    std::fs::write(upload.join(".htaccess"), "secret").unwrap();
    let state = site.state(Mode::Serve).await;

    // HTML and SVG are downloaded, not opened, and in a sandbox without scripts.
    for name in ["evil.html", "logo.svg"] {
        let (status, h) = fetch(&state, &format!("/upload/iblock/{name}")).await;
        assert_eq!(status, StatusCode::OK, "{name}");
        assert_eq!(header(&h, "content-type"), "application/octet-stream");
        assert_eq!(header(&h, "content-disposition"), "attachment");
        assert!(header(&h, "content-security-policy").starts_with("sandbox"));
    }
    // An image is shown, but the type is not sniffed and scripts are forbidden.
    let (status, h) = fetch(&state, "/upload/iblock/photo.jpg").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(header(&h, "content-type"), "image/jpeg");
    assert_eq!(header(&h, "content-disposition"), "");
    assert_eq!(header(&h, "x-content-type-options"), "nosniff");
    assert!(header(&h, "content-security-policy").starts_with("sandbox"));
    let (_, h) = fetch(&state, "/upload/iblock/price.pdf").await;
    assert_eq!(header(&h, "content-type"), "application/pdf");
    assert_eq!(header(&h, "content-disposition"), "");
    // Hidden files: neither directly nor through encoding.
    for uri in ["/upload/iblock/.htaccess", "/upload/iblock/%2ehtaccess"] {
        assert_eq!(fetch(&state, uri).await.0, StatusCode::NOT_FOUND, "{uri}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn template_sources_stay_hidden() {
    let site = TestSite::new().await;
    site.write("local/templates/main/secret.toml", "token = \"x\"");
    site.write("local/templates/main/.env", "KEY=x");
    let state = site.state(Mode::Serve).await;
    let base = "/local/templates/main";
    let (status, _) = fetch(&state, &format!("{base}/template_styles.css")).await;
    assert_eq!(status, StatusCode::OK);
    for path in [
        "layout.html",
        "layout.%68tml",
        "layout.HTML",
        "secret.toml",
        "secret.%74oml",
        ".env",
        "%2eenv",
        "layout.html%00.css",
    ] {
        let (status, _) = fetch(&state, &format!("{base}/{path}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn https_only_from_trusted_proxy() {
    let site = TestSite::new().await;
    let path = site.root().join("bystrex.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    let start = text.find("[security]").unwrap();
    let config = "[security]\ntrusted_proxies = [\"127.0.0.1\"]\n";
    std::fs::write(&path, format!("{}{config}", &text[..start])).unwrap();
    let state = site.state(Mode::Serve).await;
    let https = || {
        Request::get("/")
            .header("x-forwarded-proto", "https")
            .body(Body::empty())
            .unwrap()
    };
    // The client called itself HTTPS: we do not believe it.
    let (_, h) = send(&state, "198.51.100.1", https()).await;
    assert_eq!(header(&h, "strict-transport-security"), "");
    let (_, h) = send(&state, "127.0.0.1", https()).await;
    assert_eq!(header(&h, "strict-transport-security"), "max-age=31536000");
}

#[tokio::test(flavor = "multi_thread")]
async fn form_from_sandboxed_frame_rejected() {
    let site = TestSite::new().await;
    let state = site.state(Mode::Serve).await;
    let body = "WEB_FORM_ID=feedback&NAME=x&EMAIL=a%40b.ru&MESSAGE=hi";
    let post = |name: &str, value: &str| {
        Request::post("/feedback/")
            .header("content-type", "application/x-www-form-urlencoded")
            .header("host", "example.com")
            .header(name, value)
            .body(Body::from(body))
            .unwrap()
    };
    for (name, value) in [("origin", "null"), ("sec-fetch-site", "cross-site")] {
        let (status, _) = send(&state, "198.51.100.7", post(name, value)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{name}");
    }
    assert_eq!(
        bystrex_db::forms::count(&site.db, "feedback")
            .await
            .unwrap(),
        0
    );
    let (status, _) = send(&state, "198.51.100.7", post("origin", "http://example.com")).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
}

async fn call(state: &AppState, method: &str, uri: &str, key: &str, body: Value) -> Value {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {key}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(status.is_success(), "{status}: {value}");
    value
}

async fn key_for(site: &TestSite, login: &str, group: i64) -> String {
    let input = UserInput {
        login: login.into(),
        email: format!("{login}@example.com"),
        active: true,
        ..UserInput::default()
    };
    let id = users::save(&site.db, None, &input, None).await.unwrap();
    let membership = Membership {
        group_id: group,
        active_from: None,
        active_to: None,
    };
    users::set_memberships(&site.db, id, &[membership])
        .await
        .unwrap();
    api_keys::issue(&site.db, id, "test").await.unwrap().1
}

#[tokio::test(flavor = "multi_thread")]
async fn editor_html_is_cleaned() {
    let site = TestSite::new().await;
    site.filter_off().await;
    let schema = site.root().join("schema/news.toml");
    let text = std::fs::read_to_string(&schema).unwrap();
    let text = text.replace("kind = \"content\"", "kind = \"content\"\nrest = true");
    std::fs::write(&schema, text).unwrap();
    let news = iblocks::by_code(&site.db, "news")
        .await
        .unwrap()
        .unwrap()
        .id;
    let editors = groups::save(
        &site.db,
        None,
        &groups::GroupInput {
            name: "Editors".into(),
            active: true,
            sort: 100,
            ..groups::GroupInput::default()
        },
    )
    .await
    .unwrap();
    groups::set_iblock_rights(&site.db, news, &[(editors, "W".into())])
        .await
        .unwrap();
    let editor = key_for(&site, "editor", editors).await;
    let admin = key_for(&site, "boss", groups::ADMINS).await;
    let state = site.state(Mode::Serve).await;
    let list = "/api/iblocks/news/elements";
    let dirty = "<p>News</p><script>alert(document.cookie)</script><img src=x onerror=alert(1)>";

    let made = call(
        &state,
        "POST",
        list,
        &editor,
        json!({"NAME": "E", "CODE": "e1", "DETAIL_TEXT": dirty}),
    )
    .await;
    let id = made["ID"].as_i64().unwrap();
    let row = bystrex_db::elements::by_id(&site.db, id)
        .await
        .unwrap()
        .unwrap();
    let detail = row.detail_text.unwrap_or_default();
    assert!(detail.contains("<p>News</p>"), "{detail}");
    assert!(
        !detail.contains("script") && !detail.contains("onerror"),
        "{detail}"
    );

    // A bypass: save a script as "text", then change the type to `html`.
    let one = format!("{list}/{id}");
    let plain = json!({"PREVIEW_TEXT": dirty, "PREVIEW_TEXT_TYPE": "text"});
    call(&state, "PATCH", &one, &editor, plain).await;
    let row = bystrex_db::elements::by_id(&site.db, id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.preview_text.as_deref(),
        Some(dirty),
        "the text is stored as is"
    );
    call(
        &state,
        "PATCH",
        &one,
        &editor,
        json!({"PREVIEW_TEXT_TYPE": "html"}),
    )
    .await;
    let row = bystrex_db::elements::by_id(&site.db, id)
        .await
        .unwrap()
        .unwrap();
    let preview = row.preview_text.unwrap_or_default();
    assert!(
        !preview.contains("script") && !preview.contains("onerror"),
        "{preview}"
    );

    // Raw HTML is trusted from an administrator.
    let raw = json!({"NAME": "A", "CODE": "a1", "DETAIL_TEXT": dirty});
    let made = call(&state, "POST", list, &admin, raw).await;
    let id = made["ID"].as_i64().unwrap();
    let row = bystrex_db::elements::by_id(&site.db, id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.detail_text.as_deref(), Some(dirty));
}
