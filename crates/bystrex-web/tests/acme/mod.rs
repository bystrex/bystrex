#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]
//! A small ACME server for tests (RFC 8555 subset) over TLS with its own test
//! root. It checks HTTP-01 by asking the site's HTTP listener for the token,
//! as a real service would, and signs the CSR with the test root for
//! `days` days. Signatures of requests are not verified: the client under
//! test is the one that signs.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use http_body_util::BodyExt;
use hyper_util::rt::TokioIo;
use rcgen::{CertificateParams, CertificateSigningRequestParams, IsCa, Issuer, KeyPair};
use serde_json::{json, Value};
use tower::ServiceExt;

pub struct Ca {
    pub root_pem: String,
    issuer: Issuer<'static, KeyPair>,
}

impl Ca {
    pub fn new() -> Self {
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let key = KeyPair::generate().unwrap();
        let root = params.self_signed(&key).unwrap();
        Self {
            root_pem: root.pem(),
            issuer: Issuer::new(params, key),
        }
    }
}

#[derive(Default)]
pub struct Inner {
    /// Validity of the next certificates, days.
    pub days: i64,
    pub issued: usize,
    /// Tokens and whether their check passed.
    authz: HashMap<usize, (String, String, bool)>,
    orders: HashMap<usize, Order>,
    /// Answers the site gave to the checks.
    pub answers: Vec<String>,
}

#[derive(Clone)]
struct Order {
    authz: Vec<usize>,
    cert: Option<String>,
}

#[derive(Clone)]
pub struct Server {
    pub base: String,
    pub inner: Arc<Mutex<Inner>>,
    ca: Arc<Ca>,
    /// The site's HTTP listener the checks go to.
    site: Router,
}

fn b64(raw: &str) -> Vec<u8> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(raw)
        .unwrap_or_default()
}

fn payload(body: &Value) -> Value {
    let raw = body["payload"].as_str().unwrap_or_default();
    if raw.is_empty() {
        return Value::Null;
    }
    serde_json::from_slice(&b64(raw)).unwrap_or(Value::Null)
}

fn reply(status: StatusCode, location: Option<String>, body: Value) -> Response {
    let mut r = (status, Json(body)).into_response();
    let h = r.headers_mut();
    h.insert("replay-nonce", "nonce".parse().unwrap());
    if let Some(l) = location {
        h.insert(header::LOCATION, l.parse().unwrap());
    }
    r
}

async fn directory(State(s): State<Server>) -> Response {
    let b = &s.base;
    reply(
        StatusCode::OK,
        None,
        json!({"newNonce": format!("{b}/nonce"), "newAccount": format!("{b}/acct"),
               "newOrder": format!("{b}/order")}),
    )
}

async fn nonce() -> Response {
    reply(StatusCode::OK, None, Value::Null)
}

async fn account(State(s): State<Server>) -> Response {
    reply(
        StatusCode::CREATED,
        Some(format!("{}/acct/1", s.base)),
        json!({"status": "valid"}),
    )
}

fn order_body(s: &Server, id: usize, o: &Order, inner: &Inner) -> Value {
    let ready = o.authz.iter().all(|a| inner.authz[a].2);
    let status = match (&o.cert, ready) {
        (Some(_), _) => "valid",
        (None, true) => "ready",
        _ => "pending",
    };
    let names: Vec<Value> = o
        .authz
        .iter()
        .map(|a| json!({"type": "dns", "value": inner.authz[a].0}))
        .collect();
    let mut body = json!({
        "status": status, "identifiers": names,
        "authorizations": o.authz.iter().map(|a| format!("{}/authz/{a}", s.base)).collect::<Vec<_>>(),
        "finalize": format!("{}/finalize/{id}", s.base),
    });
    if o.cert.is_some() {
        body["certificate"] = format!("{}/cert/{id}", s.base).into();
    }
    body
}

async fn new_order(State(s): State<Server>, Json(body): Json<Value>) -> Response {
    let p = payload(&body);
    let mut inner = s.inner.lock().unwrap();
    let mut authz = Vec::new();
    for ident in p["identifiers"].as_array().cloned().unwrap_or_default() {
        let id = inner.authz.len() + 1;
        let domain = ident["value"].as_str().unwrap_or_default().to_owned();
        inner
            .authz
            .insert(id, (domain, format!("token_{id}"), false));
        authz.push(id);
    }
    let id = inner.orders.len() + 1;
    let order = Order { authz, cert: None };
    inner.orders.insert(id, order.clone());
    let body = order_body(&s, id, &order, &inner);
    reply(
        StatusCode::CREATED,
        Some(format!("{}/order/{id}", s.base)),
        body,
    )
}

async fn get_order(State(s): State<Server>, Path(id): Path<usize>) -> Response {
    let inner = s.inner.lock().unwrap();
    let order = inner.orders[&id].clone();
    let body = order_body(&s, id, &order, &inner);
    reply(StatusCode::OK, Some(format!("{}/order/{id}", s.base)), body)
}

fn authz_body(s: &Server, id: usize, (domain, token, ok): &(String, String, bool)) -> Value {
    let status = if *ok { "valid" } else { "pending" };
    json!({"status": status, "identifier": {"type": "dns", "value": domain},
           "challenges": [{"type": "http-01", "url": format!("{}/chall/{id}", s.base),
                           "token": token, "status": status}]})
}

async fn get_authz(State(s): State<Server>, Path(id): Path<usize>) -> Response {
    let a = s.inner.lock().unwrap().authz[&id].clone();
    reply(StatusCode::OK, None, authz_body(&s, id, &a))
}

/// The HTTP-01 check: asks the site for the token like a real service.
async fn challenge(State(s): State<Server>, Path(id): Path<usize>) -> Response {
    let (domain, token, _) = s.inner.lock().unwrap().authz[&id].clone();
    let request = Request::get(format!("/.well-known/acme-challenge/{token}"))
        .header(header::HOST, &domain)
        .body(Body::empty())
        .unwrap();
    let answer = s.site.clone().oneshot(request).await.unwrap();
    let ok_status = answer.status() == StatusCode::OK;
    let text = String::from_utf8(
        answer
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    let passed =
        ok_status && text.starts_with(&format!("{token}.")) && text.len() > token.len() + 10;
    let mut inner = s.inner.lock().unwrap();
    inner.answers.push(text);
    if let Some(a) = inner.authz.get_mut(&id) {
        a.2 = passed;
    }
    let a = inner.authz[&id].clone();
    let status = if a.2 { "valid" } else { "invalid" };
    reply(
        StatusCode::OK,
        None,
        json!({"type": "http-01", "url": format!("{}/chall/{id}", s.base), "token": a.1, "status": status}),
    )
}

async fn finalize(
    State(s): State<Server>,
    Path(id): Path<usize>,
    Json(body): Json<Value>,
) -> Response {
    let der = b64(payload(&body)["csr"].as_str().unwrap_or_default());
    let mut csr = CertificateSigningRequestParams::from_der(
        &rustls::pki_types::CertificateSigningRequestDer::from(der),
    )
    .unwrap();
    let mut inner = s.inner.lock().unwrap();
    let now = time::OffsetDateTime::now_utc();
    csr.params.not_before = now - time::Duration::hours(1);
    csr.params.not_after = now + time::Duration::days(inner.days);
    let leaf = csr.signed_by(&s.ca.issuer).unwrap();
    inner.issued += 1;
    let chain = format!("{}{}", leaf.pem(), s.ca.root_pem);
    if let Some(o) = inner.orders.get_mut(&id) {
        o.cert = Some(chain);
    }
    let order = inner.orders[&id].clone();
    let body = order_body(&s, id, &order, &inner);
    reply(StatusCode::OK, Some(format!("{}/order/{id}", s.base)), body)
}

async fn certificate(State(s): State<Server>, Path(id): Path<usize>, _: HeaderMap) -> Response {
    let chain = s.inner.lock().unwrap().orders[&id]
        .cert
        .clone()
        .unwrap_or_default();
    let mut r = (StatusCode::OK, chain).into_response();
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        "application/pem-certificate-chain".parse().unwrap(),
    );
    r.headers_mut()
        .insert("replay-nonce", "nonce".parse().unwrap());
    r
}

/// Starts the server on `https://localhost:<port>`; checks go to `site`.
pub async fn start(site: Router, days: i64) -> (Server, Arc<Ca>) {
    let ca = Arc::new(Ca::new());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = Server {
        base: format!("https://localhost:{port}"),
        inner: Arc::new(Mutex::new(Inner {
            days,
            ..Inner::default()
        })),
        ca: ca.clone(),
        site,
    };
    let app = Router::new()
        .route("/dir", get(directory))
        .route("/nonce", get(nonce).head(nonce))
        .route("/acct", post(account))
        .route("/order", post(new_order))
        .route("/order/{id}", post(get_order))
        .route("/authz/{id}", post(get_authz))
        .route("/chall/{id}", post(challenge))
        .route("/finalize/{id}", post(finalize))
        .route("/cert/{id}", post(certificate))
        .with_state(server.clone());
    // The server's own certificate, from the same test root.
    let key = KeyPair::generate().unwrap();
    let cert = CertificateParams::new(vec!["localhost".to_owned()])
        .unwrap()
        .signed_by(&key, &ca.issuer)
        .unwrap();
    let mut tls = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![cert.der().clone()],
        rustls::pki_types::PrivateKeyDer::try_from(key.serialize_der()).unwrap(),
    )
    .unwrap();
    tls.alpn_protocols = vec![b"http/1.1".to_vec()];
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(tls));
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let (acceptor, app) = (acceptor.clone(), app.clone());
            tokio::spawn(async move {
                let Ok(stream) = acceptor.accept(stream).await else {
                    return;
                };
                let service = hyper_util::service::TowerToHyperService::new(
                    app.map_request(|r: Request<hyper::body::Incoming>| r.map(Body::new)),
                );
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), service)
                    .await;
            });
        }
    });
    (server, ca)
}
