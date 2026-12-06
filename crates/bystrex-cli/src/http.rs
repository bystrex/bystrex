//! HTTP server with time and connection limits.
//!
//! `axum::serve` does not limit header read time: a slow client
//! ("slowloris") could hold connections indefinitely. Here every
//! connection has a hyper timer, the request body has an idle limit, the handler has
//! a time limit, and the number of concurrent connections is capped.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use axum::Router;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::server::graceful::GracefulShutdown;
use hyper_util::service::TowerToHyperService;
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tower::ServiceExt;
use tower_http::timeout::{RequestBodyTimeoutLayer, TimeoutLayer};

/// Server limits.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Request headers must arrive in full within this time.
    pub header_read: Duration,
    /// The request body cannot stay silent longer than this.
    pub body_idle: Duration,
    /// The handler responds within this time, otherwise `408`.
    pub handler: Duration,
    /// No more concurrent connections than this.
    pub max_connections: usize,
    /// How long to wait for unfinished requests on shutdown.
    pub drain: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            header_read: Duration::from_secs(15),
            body_idle: Duration::from_secs(30),
            handler: Duration::from_secs(300),
            max_connections: 4096,
            drain: Duration::from_secs(30),
        }
    }
}

/// Accepts connections until the `shutdown` signal, then waits for started requests.
/// The client address is passed to handlers as `ConnectInfo<SocketAddr>`.
pub async fn serve(
    listener: TcpListener,
    router: Router,
    shutdown: impl Future<Output = ()>,
) -> std::io::Result<()> {
    serve_with(listener, router, shutdown, Limits::default()).await
}

/// [`serve`] with the given limits.
pub async fn serve_with(
    listener: TcpListener,
    router: Router,
    shutdown: impl Future<Output = ()>,
    limits: Limits,
) -> std::io::Result<()> {
    serve_tls(listener, router, shutdown, limits, None).await
}

/// [`serve_with`] over TLS when `tls` is given: the handshake must finish
/// within the header read time.
pub async fn serve_tls(
    listener: TcpListener,
    router: Router,
    shutdown: impl Future<Output = ()>,
    limits: Limits,
    tls: Option<tokio_rustls::TlsAcceptor>,
) -> std::io::Result<()> {
    let router = router
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            limits.handler,
        ))
        .layer(RequestBodyTimeoutLayer::new(limits.body_idle));
    let graceful = GracefulShutdown::new();
    let slots = Arc::new(Semaphore::new(limits.max_connections));
    tokio::pin!(shutdown);
    loop {
        let permit = tokio::select! {
            permit = slots.clone().acquire_owned() => match permit {
                Ok(p) => p,
                Err(_) => break,
            },
            () = &mut shutdown => break,
        };
        let (stream, peer) = tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok(pair) => pair,
                Err(error) => {
                    // Out of descriptors and the like: do not spin idly.
                    tracing::warn!(%error, "connection not accepted");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            },
            () = &mut shutdown => break,
        };
        let _ = stream.set_nodelay(true);
        let service = router
            .clone()
            .map_request(move |request: Request<Incoming>| {
                let mut request = request.map(Body::new);
                request.extensions_mut().insert(ConnectInfo(peer));
                request
            });
        let header_read = limits.header_read;
        let builder = move || {
            let mut b = http1::Builder::new();
            b.timer(TokioTimer::new()).header_read_timeout(header_read);
            b
        };
        let service = TowerToHyperService::new(service);
        match &tls {
            None => {
                let connection =
                    graceful.watch(builder().serve_connection(TokioIo::new(stream), service));
                tokio::spawn(async move {
                    if let Err(error) = connection.await {
                        tracing::debug!(%error, %peer, "connection closed with an error");
                    }
                    drop(permit);
                });
            }
            Some(acceptor) => {
                let acceptor = acceptor.clone();
                let watcher = graceful.watcher();
                let handshake = limits.header_read;
                tokio::spawn(async move {
                    let stream =
                        match tokio::time::timeout(handshake, acceptor.accept(stream)).await {
                            Ok(Ok(stream)) => stream,
                            _ => return,
                        };
                    let connection =
                        watcher.watch(builder().serve_connection(TokioIo::new(stream), service));
                    if let Err(error) = connection.await {
                        tracing::debug!(%error, %peer, "TLS connection closed with an error");
                    }
                    drop(permit);
                });
            }
        }
    }
    drop(listener);
    tokio::select! {
        () = graceful.shutdown() => {}
        () = tokio::time::sleep(limits.drain) => {
            tracing::warn!("not all requests finished in {} s", limits.drain.as_secs());
        }
    }
    Ok(())
}
