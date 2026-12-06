//! `bystrex serve` with `[https]`: the site on the HTTPS listener with a
//! certificate from ACME, and the HTTP listener for ACME checks and the
//! redirect to HTTPS. The certificate is renewed in the background.

use std::path::Path;
use std::sync::Arc;

use anyhow::Context;
use axum::http::{header, HeaderValue};
use bystrex_core::https::HttpsConfig;
use bystrex_web::https::{server_config, Https, HSTS};
use bystrex_web::AppState;

use crate::http::{serve_tls, serve_with, Limits};

pub async fn serve(root: &Path, state: AppState, config: HttpsConfig) -> anyhow::Result<()> {
    let https = Arc::new(Https::new(root, config.clone()));
    let plain = tokio::net::TcpListener::bind(&config.http_bind)
        .await
        .with_context(|| format!("could not bind address {}", config.http_bind))?;
    let secure = tokio::net::TcpListener::bind(&config.bind)
        .await
        .with_context(|| format!("could not bind address {}", config.bind))?;
    println!(
        "Bystrex: https://{} (HTTPS {}, HTTP {})",
        config.domains.join(", https://"),
        secure.local_addr()?,
        plain.local_addr()?
    );
    if !https.resolver.has_certificate() {
        println!("Getting a certificate from {}", config.directory());
    }
    https.clone().spawn_renewal();

    let db = state.db().clone();
    let mut router = bystrex_admin::router(state).context("the admin did not load")?;
    if config.hsts {
        router = router.layer(axum::middleware::map_response(
            |mut response: axum::response::Response| async move {
                response.headers_mut().insert(
                    header::STRICT_TRANSPORT_SECURITY,
                    HeaderValue::from_static(HSTS),
                );
                response
            },
        ));
    }
    let acceptor = tokio_rustls::TlsAcceptor::from(server_config(https.resolver.clone()));
    let stop = || async {
        tokio::signal::ctrl_c().await.ok();
    };
    let (a, b) = tokio::join!(
        serve_with(plain, https.http_router(), stop(), Limits::default()),
        serve_tls(secure, router, stop(), Limits::default(), Some(acceptor)),
    );
    a?;
    b?;
    db.close().await;
    Ok(())
}
