use axum::http::{header, HeaderMap, Request};

use super::{encoding, has_own_cookie, key, shareable};

fn request(uri: &str, headers: &[(&str, &str)]) -> axum::extract::Request {
    let mut builder = Request::get(uri);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    builder.body(axum::body::Body::empty()).unwrap()
}

fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
    request("/", pairs).headers().clone()
}

#[test]
fn own_cookies_and_credentials_skip_the_cache() {
    assert!(key(&mut request("/news/", &[("cookie", "_ga=1; theme=dark")])).is_some());
    for cookie in [
        "BYSTREX_SALE_UID=x",
        "a=1; BYSTREX_ADMIN=y",
        "BX_SOCSERV=z",
        "BITRIX_SM_LOGIN=q",
    ] {
        assert!(has_own_cookie(&headers(&[("cookie", cookie)])), "{cookie}");
        assert!(
            key(&mut request("/", &[("cookie", cookie)])).is_none(),
            "{cookie}"
        );
    }
    assert!(key(&mut request("/", &[("authorization", "Basic eDp5")])).is_none());
    let mut post = request("/", &[]);
    *post.method_mut() = axum::http::Method::POST;
    assert!(key(&mut post).is_none());
    for path in ["/api/v1/x", "/upload/a.jpg", "/bitrix/admin/", "/healthz"] {
        assert!(key(&mut request(path, &[])).is_none(), "{path}");
    }
    let long = format!("/?q={}", "a".repeat(3000));
    assert!(key(&mut request(&long, &[])).is_none());
}

#[test]
fn key_separates_hosts_queries_fragments_and_encodings() {
    let k = |uri: &str, h: &[(&str, &str)]| key(&mut request(uri, h)).unwrap();
    let base = k("/news/", &[("host", "a.ru")]);
    assert_ne!(base, k("/news/", &[("host", "b.ru")]));
    assert_ne!(base, k("/news/?page=2", &[("host", "a.ru")]));
    assert_ne!(
        base,
        k("/news/", &[("host", "a.ru"), ("hx-request", "true")])
    );
    assert_ne!(
        base,
        k("/news/", &[("host", "a.ru"), ("accept-encoding", "gzip")])
    );
    assert_eq!(base, k("/news/", &[("host", "A.RU")]));
    // The encoding passed on is the one in the key.
    let mut r = request("/", &[("accept-encoding", "gzip, deflate, br")]);
    key(&mut r).unwrap();
    assert_eq!(r.headers()[header::ACCEPT_ENCODING], "br");
}

#[test]
fn encoding_honours_refusals() {
    assert_eq!(
        encoding(&headers(&[("accept-encoding", "br;q=0, gzip")])),
        "gzip"
    );
    assert_eq!(encoding(&headers(&[("accept-encoding", "identity")])), "");
    assert_eq!(encoding(&headers(&[])), "");
}

#[test]
fn only_answers_for_everyone_are_shared() {
    assert!(shareable(&headers(&[(
        "vary",
        "Accept-Encoding, HX-Request"
    )])));
    assert!(!shareable(&headers(&[("set-cookie", "a=1")])));
    assert!(!shareable(&headers(&[("cache-control", "no-store")])));
    assert!(!shareable(&headers(&[(
        "cache-control",
        "private, max-age=0"
    )])));
    assert!(!shareable(&headers(&[("vary", "Cookie")])));
}
