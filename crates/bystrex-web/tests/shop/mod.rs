#![allow(dead_code)]
//! Shop test site: the sample site with `fixtures/catalog.json`, the shop on,
//! a basket page and a checkout page; requests with the visitor cookie.

use std::path::PathBuf;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use bystrex_core::migrate::Reader;
use bystrex_db::import::{self, Options};
use bystrex_web::{router, AppState, Mode};
use http_body_util::BodyExt;
use sha2::{Digest, Sha256};
use tower::ServiceExt;

use crate::common::TestSite;

pub const CHECKOUT: &str = "---\ntitle: Checkout\n---\n{{ block(\"bx:sale.order.ajax\") }}";
pub const PAGE: &str = "---\ntitle: Basket\n---\n{{ block(\"bx:sale.basket.basket\") }}";

pub async fn shop() -> (TestSite, AppState, i64, i64) {
    let site = TestSite::new().await;
    let toml = std::fs::read_to_string(site.root().join("bystrex.toml")).unwrap();
    site.write(
        "bystrex.toml",
        &toml.replace("shop = false", "").replacen(
            "catalog = false",
            "catalog = true\nshop = true",
            1,
        ),
    );
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/catalog.json");
    let opts = Options {
        catalog: true,
        exchange_codes: false,
    };
    import::run_with(&site.db, Reader::open(&path).unwrap(), opts)
        .await
        .unwrap();
    std::fs::create_dir_all(site.root().join("pages/personal")).unwrap();
    site.write("pages/personal/cart.html", PAGE);
    std::fs::create_dir_all(site.root().join("pages/personal/order")).unwrap();
    site.write("pages/personal/order/make.html", CHECKOUT);
    let id = |x: &'static str| {
        let db = site.db.clone();
        async move {
            sqlx::query_scalar::<_, i64>("SELECT id FROM elements WHERE xml_id = ?1")
                .bind(x)
                .fetch_one(db.read())
                .await
                .unwrap()
        }
    };
    let (drill, saw) = (id("t-drill").await, id("t-saw").await);
    let state = site.state(Mode::Serve).await;
    (site, state, drill, saw)
}

pub struct Reply {
    pub status: StatusCode,
    pub location: Option<String>,
    pub cookie: Option<String>,
    pub body: String,
}

pub async fn send(state: &AppState, req: Request<Body>) -> Reply {
    let r = router(state.clone()).oneshot(req).await.unwrap();
    let h = |n: &str| r.headers().get(n).map(|v| v.to_str().unwrap().to_owned());
    let (status, location, cookie) = (r.status(), h("location"), h("set-cookie"));
    let bytes = r.into_body().collect().await.unwrap().to_bytes();
    Reply {
        status,
        location,
        cookie,
        body: String::from_utf8_lossy(&bytes).into_owned(),
    }
}

pub async fn page(state: &AppState, token: &str) -> Reply {
    page_at(state, "/personal/cart/", token).await
}

pub async fn page_at(state: &AppState, path: &str, token: &str) -> Reply {
    let req = Request::get(path)
        .header("cookie", format!("BYSTREX_SALE_UID={token}"))
        .body(Body::empty())
        .unwrap();
    send(state, req).await
}

pub async fn post(
    state: &AppState,
    token: Option<&str>,
    origin: Option<&str>,
    form: &str,
) -> Reply {
    post_to(state, "/catalog/", token, origin, form).await
}

pub async fn post_to(
    state: &AppState,
    path: &str,
    token: Option<&str>,
    origin: Option<&str>,
    form: &str,
) -> Reply {
    let mut req = Request::post(path).header("content-type", "application/x-www-form-urlencoded");
    if let Some(t) = token {
        req = req.header("cookie", format!("BYSTREX_SALE_UID={t}"));
    }
    if let Some(o) = origin {
        req = req.header("origin", o);
    }
    send(state, req.body(Body::from(form.to_owned())).unwrap()).await
}

pub fn sessid(token: &str) -> String {
    let mut h = Sha256::new();
    h.update(b"bystrex-sessid:");
    h.update(token.as_bytes());
    h.finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()[..32]
        .to_owned()
}

pub async fn new_visitor(state: &AppState) -> String {
    let r = send(state, Request::get("/").body(Body::empty()).unwrap()).await;
    let cookie = r.cookie.expect("a basket cookie");
    assert!(
        cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax"),
        "{cookie}"
    );
    let start = "BYSTREX_SALE_UID=".len();
    cookie[start..start + 64].to_owned()
}
