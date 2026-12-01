//! A local OAuth 2.0 server for external service login tests.

use std::collections::BTreeMap;

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::routing::{get, post};
use axum::Router;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

pub const CALLBACK: &str = "http://localhost:8080/bitrix/tools/oauth/oauth2.php";

/// The mock server: code `good-<id>` → token `tok-<id>` → profile `sub = <id>`.
pub async fn provider() -> String {
    fn reply(
        status: StatusCode,
        body: Value,
    ) -> (StatusCode, [(&'static str, &'static str); 1], String) {
        (
            status,
            [("content-type", "application/json")],
            body.to_string(),
        )
    }
    async fn token(body: String) -> (StatusCode, [(&'static str, &'static str); 1], String) {
        let f: BTreeMap<String, String> = body
            .split('&')
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| {
                let v = percent_encoding::percent_decode_str(&v.replace('+', " "))
                    .decode_utf8_lossy()
                    .into_owned();
                (k.to_owned(), v)
            })
            .collect();
        let ok = f.get("grant_type").map(String::as_str) == Some("authorization_code")
            && f.get("client_id").map(String::as_str) == Some("bx-client")
            && f.get("client_secret").map(String::as_str) == Some("bx-secret")
            && f.get("redirect_uri").map(String::as_str) == Some(CALLBACK)
            && f.get("code_verifier").is_some_and(|v| v.len() >= 43);
        match f.get("code").and_then(|c| c.strip_prefix("good-")) {
            Some(id) if ok => reply(StatusCode::OK, json!({"access_token": format!("tok-{id}")})),
            _ => reply(StatusCode::BAD_REQUEST, json!({"error": "invalid_grant"})),
        }
    }
    async fn me(headers: HeaderMap) -> (StatusCode, [(&'static str, &'static str); 1], String) {
        let auth = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        match auth.strip_prefix("Bearer tok-") {
            Some(id) => reply(
                StatusCode::OK,
                json!({"sub": id, "email": format!("{id}@example.com"),
                       "given_name": "John", "family_name": id}),
            ),
            None => reply(StatusCode::UNAUTHORIZED, json!({"error": "invalid_token"})),
        }
    }
    let app = Router::new()
        .route("/token", post(token))
        .route("/me", get(me));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

/// A browser with several cookies.
pub struct Browser {
    pub state: bystrex_web::AppState,
    pub jar: BTreeMap<String, String>,
}

pub struct Hop {
    pub status: StatusCode,
    pub location: String,
    pub body: String,
}

impl Browser {
    pub async fn get(&mut self, path: &str) -> Hop {
        let cookie: Vec<String> = self.jar.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let request = Request::get(path)
            .header("cookie", cookie.join("; "))
            .body(Body::empty())
            .unwrap();
        let response = bystrex_admin::router(self.state.clone())
            .unwrap()
            .oneshot(request)
            .await
            .unwrap();
        for set in response.headers().get_all("set-cookie") {
            let pair = set.to_str().unwrap().split(';').next().unwrap();
            let (k, v) = pair.split_once('=').unwrap();
            if v.is_empty() {
                self.jar.remove(k);
            } else {
                self.jar.insert(k.into(), v.into());
            }
        }
        let status = response.status();
        let location = response
            .headers()
            .get("location")
            .map(|v| v.to_str().unwrap().to_owned())
            .unwrap_or_default();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        Hop {
            status,
            location,
            body: String::from_utf8_lossy(&bytes).replace("&#x2f;", "/"),
        }
    }

    /// Login through a service: the start, "consent" at the service, the callback.
    pub async fn sign_in(&mut self, base: &str, user: &str) -> Hop {
        let start = self
            .get("/bitrix/tools/oauth/oauth2.php?backurl=%2Flogin%2F")
            .await;
        assert_eq!(start.status, StatusCode::FOUND, "{}", start.body);
        assert!(
            start
                .location
                .starts_with(&format!("{base}/auth?response_type=code")),
            "{}",
            start.location
        );
        assert!(
            start.location.contains("code_challenge_method=S256"),
            "{}",
            start.location
        );
        let state = start
            .location
            .split("state=")
            .nth(1)
            .unwrap()
            .split('&')
            .next()
            .unwrap()
            .to_owned();
        self.get(&format!(
            "/bitrix/tools/oauth/oauth2.php?code=good-{user}&state={state}"
        ))
        .await
    }
}
