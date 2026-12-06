#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Built-in HTTPS against a test ACME server: the certificate is issued for
//! the configured domains through the HTTP-01 check, saved readable by the
//! owner only and loaded without a restart; a certificate close to expiry is
//! renewed, a fresh one is not. The HTTP listener answers only known tokens
//! and redirects to a configured domain whatever `Host` says.

mod acme;

use std::sync::Arc;
use std::time::SystemTime;

use axum::body::Body;
use axum::http::{header, Request, StatusCode, Uri};
use bystrex_core::https::HttpsConfig;
use bystrex_web::https::{due, leaf_info, redirect_target, Https};
use tower::ServiceExt;

fn config(directory: String, ca_root: String) -> HttpsConfig {
    HttpsConfig {
        domains: vec!["shop.example.test".into(), "www.shop.example.test".into()],
        email: Some("admin@example.test".into()),
        directory: Some(directory),
        ca_root: Some(ca_root),
        ..HttpsConfig::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn certificate_is_issued_and_renewed() {
    let root = tempfile::tempdir().unwrap();
    // The ACME server needs the site's HTTP listener, the site needs the server address.
    let placeholder = Arc::new(Https::new(root.path(), HttpsConfig::default()));
    let challenges = placeholder.challenges.clone();
    let site = placeholder.http_router();
    let (server, ca) = acme::start(site, 10).await;
    let ca_file = root.path().join("test-ca.pem");
    std::fs::write(&ca_file, &ca.root_pem).unwrap();
    let cfg = config(
        format!("{}/dir", server.base),
        ca_file.display().to_string(),
    );
    let https = Https {
        config: cfg.clone(),
        dir: bystrex_web::https::dir(root.path()),
        challenges,
        resolver: placeholder.resolver.clone(),
    };
    assert!(!https.resolver.has_certificate());

    assert!(
        https.maintain(SystemTime::now()).await.unwrap(),
        "first issue"
    );
    assert!(https.resolver.has_certificate());
    let chain = std::fs::read_to_string(https.dir.join("cert.pem")).unwrap();
    let (names, _) = leaf_info(&chain).unwrap();
    assert!(names.contains(&"shop.example.test".to_owned()));
    assert!(names.contains(&"www.shop.example.test".to_owned()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for f in ["cert.pem", "key.pem", "account.json"] {
            let mode = std::fs::metadata(https.dir.join(f))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "{f}");
        }
    }
    {
        let inner = server.inner.lock().unwrap();
        assert_eq!(inner.issued, 1);
        assert!(
            inner.answers.iter().all(|a| a.starts_with("token_")),
            "{:?}",
            inner.answers
        );
    }

    // Ten days left: renewed.
    server.inner.lock().unwrap().days = 90;
    assert!(due(&cfg, &https.dir, SystemTime::now()));
    assert!(https.maintain(SystemTime::now()).await.unwrap(), "renewal");
    assert_eq!(server.inner.lock().unwrap().issued, 2);
    // Ninety days left: nothing to do, the account is reused.
    assert!(!https.maintain(SystemTime::now()).await.unwrap());
    assert_eq!(server.inner.lock().unwrap().issued, 2);
    // A new domain in the settings needs a new certificate.
    let mut more = cfg.clone();
    more.domains.push("new.example.test".into());
    assert!(due(&more, &https.dir, SystemTime::now()));
    // Tokens are forgotten after the order.
    assert!(https.challenges.get("token_1").is_none());
}

#[tokio::test]
async fn http_listener_answers_only_known_tokens_and_own_domains() {
    let root = tempfile::tempdir().unwrap();
    let cfg = HttpsConfig {
        domains: vec!["shop.example.test".into()],
        ..HttpsConfig::default()
    };
    let https = Arc::new(Https::new(root.path(), cfg.clone()));
    let router = https.http_router();
    for path in [
        "/.well-known/acme-challenge/unknown",
        "/.well-known/acme-challenge/..%2F..%2Fsecrets",
        "/.well-known/acme-challenge/a.b",
    ] {
        let r = router
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::NOT_FOUND, "{path}");
    }
    // A foreign Host does not choose where the redirect goes.
    let r = router
        .clone()
        .oneshot(
            Request::get("/catalog/?a=1")
                .header(header::HOST, "evil.test")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::MOVED_PERMANENTLY);
    assert_eq!(
        r.headers()[header::LOCATION],
        "https://shop.example.test/catalog/?a=1"
    );
    let uri: Uri = "/x".parse().unwrap();
    assert_eq!(
        redirect_target(&cfg, Some("SHOP.example.test:80"), &uri).as_deref(),
        Some("https://shop.example.test/x")
    );
    // Without domains there is nothing to issue and nowhere to redirect.
    assert_eq!(
        redirect_target(&HttpsConfig::default(), Some("a.test"), &uri),
        None
    );
    assert!(HttpsConfig {
        domains: vec!["*.example.test".into()],
        ..HttpsConfig::default()
    }
    .problems()
    .iter()
    .any(|p| p.contains("not a domain")));
}
