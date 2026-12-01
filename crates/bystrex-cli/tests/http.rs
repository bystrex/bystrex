#![allow(clippy::unwrap_used, clippy::expect_used)]
//! HTTP server limits: slow client and long handler attacks.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use axum::extract::ConnectInfo;
use axum::routing::{get, post};
use axum::Router;
use bystrex_cli::http::{serve_with, Limits};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const SHORT: Duration = Duration::from_millis(300);

async fn start(limits: Limits) -> (SocketAddr, tokio::sync::oneshot::Sender<()>) {
    let router = Router::new()
        .route(
            "/",
            get(|ConnectInfo(peer): ConnectInfo<SocketAddr>| async move { peer.ip().to_string() }),
        )
        .route(
            "/slow",
            get(|| async {
                tokio::time::sleep(Duration::from_secs(30)).await;
                "late"
            }),
        )
        .route("/echo", post(|body: String| async move { body }));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(serve_with(
        listener,
        router,
        async {
            stopped.await.ok();
        },
        limits,
    ));
    (address, stop)
}

fn limits() -> Limits {
    Limits {
        header_read: SHORT,
        body_idle: SHORT,
        handler: SHORT,
        max_connections: 2,
        drain: SHORT,
    }
}

async fn exchange(address: SocketAddr, request: &[u8]) -> String {
    let mut stream = TcpStream::connect(address).await.unwrap();
    stream.write_all(request).await.unwrap();
    let mut out = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut out))
        .await
        .expect("the server did not close the connection")
        .ok();
    String::from_utf8_lossy(&out).into_owned()
}

#[tokio::test]
async fn serves_requests_with_client_address() {
    let (address, _stop) = start(limits()).await;
    let reply = exchange(
        address,
        b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
    assert!(reply.ends_with("127.0.0.1"), "{reply}");
}

/// Attack: headers drip in ("slowloris"); the connection is closed.
#[tokio::test]
async fn slow_headers_are_cut_off() {
    let (address, _stop) = start(limits()).await;
    let started = Instant::now();
    let reply = exchange(address, b"GET / HTTP/1.1\r\nHost: x\r\n").await;
    assert!(started.elapsed() < Duration::from_secs(3));
    assert!(!reply.contains("200 OK"), "{reply}");
}

/// Attack: the declared body never arrives; the request does not hang.
#[tokio::test]
async fn stalled_body_is_cut_off() {
    let (address, _stop) = start(limits()).await;
    let started = Instant::now();
    let reply = exchange(
        address,
        b"POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: 100\r\nConnection: close\r\n\r\nabc",
    )
    .await;
    assert!(started.elapsed() < Duration::from_secs(3), "{reply}");
    assert!(!reply.starts_with("HTTP/1.1 200"), "{reply}");
}

/// A long handler gets 408 instead of holding the connection.
#[tokio::test]
async fn slow_handler_times_out() {
    let (address, _stop) = start(limits()).await;
    let reply = exchange(
        address,
        b"GET /slow HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(reply.starts_with("HTTP/1.1 408"), "{reply}");
}

/// The number of connections is capped: an extra one waits until a slot frees up.
#[tokio::test]
async fn connections_are_limited() {
    let (address, _stop) = start(Limits {
        header_read: Duration::from_secs(2),
        ..limits()
    })
    .await;
    let _a = TcpStream::connect(address).await.unwrap();
    let _b = TcpStream::connect(address).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let started = Instant::now();
    let reply = exchange(
        address,
        b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
    assert!(
        started.elapsed() >= Duration::from_millis(1500),
        "the third connection was served while two slots were busy"
    );
}
