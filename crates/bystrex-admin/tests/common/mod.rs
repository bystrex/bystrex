#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]
//! Shared setup: the sample site with the `fixtures/migrate.json` fixture, users
//! and a client that keeps the session cookie and the form token.

use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use bystrex_db::users::{self, Membership, UserInput};
use bystrex_db::{project_import, Db};
use bystrex_web::{AppState, Mode};
use http_body_util::BodyExt;
use tempfile::TempDir;
use tower::ServiceExt;

pub const PASSWORD: &str = "password-123";

pub fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

pub struct TestSite {
    pub dir: TempDir,
    pub db: Db,
    pub state: AppState,
}

impl TestSite {
    /// Disables the proactive filter: the test checks the handler's own protection
    /// (escaping, sanitizing, path checks) without it.
    pub async fn filter_off(&self) {
        let mut filter = bystrex_db::security_filter::get(&self.db).await.unwrap();
        filter.active = false;
        bystrex_db::security_filter::save(&self.db, &filter)
            .await
            .unwrap();
        self.state.reload_filter().await;
    }

    pub async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        copy_dir(
            &repo().join("crates/bystrex-cli/templates/site"),
            dir.path(),
        );
        std::fs::remove_file(dir.path().join("pages/about.md")).unwrap();
        let theme = dir.path().join("local/templates/main");
        std::fs::write(theme.join("services.html"), "{% extends \"layout.html\" %}").unwrap();
        std::fs::write(theme.join("services.element.html"), "{{ element.name }}").unwrap();
        let db = Db::memory().await.unwrap();
        let outcome = project_import::import_file(
            &db,
            dir.path(),
            &repo().join("fixtures/migrate.json"),
            None,
        )
        .await
        .unwrap();
        assert_eq!(outcome.report.error_count, 0, "{:?}", outcome.report.errors);
        let state = AppState::new(dir.path(), db.clone(), Mode::Dev)
            .await
            .unwrap();
        Self { dir, db, state }
    }

    /// Installs a module from `fixtures/modules/<id>` into `local/modules/` and reloads the site.
    pub async fn install_module(&self, id: &str) {
        copy_dir(
            &repo().join("fixtures/modules").join(id),
            &self.root().join("local/modules").join(id),
        );
        let site = self.state.reload().await.unwrap();
        assert!(
            site.project
                .packages
                .iter()
                .any(|p| p.id() == id && p.enabled),
            "module {id} not loaded: {:?}",
            bystrex_core::Project::load_lenient(self.root()).1
        );
        let errors = self.state.plugin_errors();
        assert!(errors.is_empty(), "{errors:?}");
    }

    pub fn root(&self) -> &Path {
        self.dir.path()
    }

    /// A user with password [`PASSWORD`] in the given groups.
    pub async fn user(&self, login: &str, groups: &[i64]) -> i64 {
        let hash = bystrex_admin::auth::hash_password(PASSWORD).unwrap();
        let input = UserInput {
            login: login.into(),
            email: format!("{login}@example.com"),
            active: true,
            ..UserInput::default()
        };
        let id = users::save(&self.db, None, &input, Some(&hash))
            .await
            .unwrap();
        let list: Vec<Membership> = groups
            .iter()
            .map(|g| Membership {
                group_id: *g,
                active_from: None,
                active_to: None,
            })
            .collect();
        users::set_memberships(&self.db, id, &list).await.unwrap();
        id
    }

    pub fn client(&self) -> Client {
        Client {
            state: self.state.clone(),
            cookie: None,
            sessid: String::new(),
            peer: None,
        }
    }

    /// A logged-in client on the desktop.
    pub async fn login(&self, login: &str) -> Client {
        let mut client = self.login_any(login).await;
        let desk = client.get("/bitrix/admin/").await;
        assert_eq!(desk.status, StatusCode::OK, "{}", desk.body);
        client
    }

    /// A logged-in client without checking admin access.
    pub async fn login_any(&self, login: &str) -> Client {
        let mut client = self.client();
        let reply = client
            .post(
                "/bitrix/admin/",
                &format!(
                    "AUTH_FORM=Y&USER_LOGIN={login}&USER_PASSWORD={}",
                    enc(PASSWORD)
                ),
            )
            .await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
        assert!(client.cookie.is_some());
        client
    }
}

pub fn enc(text: &str) -> String {
    percent_encoding::utf8_percent_encode(text, percent_encoding::NON_ALPHANUMERIC).to_string()
}

pub struct Reply {
    pub status: StatusCode,
    pub location: Option<String>,
    pub set_cookie: Option<String>,
    pub headers: axum::http::HeaderMap,
    pub body: String,
}

pub struct Client {
    state: AppState,
    pub cookie: Option<String>,
    /// The form token from the last opened page.
    pub sessid: String,
    /// The connection address as the server sees it; `None` means no address.
    pub peer: Option<std::net::SocketAddr>,
}

impl Client {
    pub async fn get(&mut self, path: &str) -> Reply {
        self.send(Request::get(path).body(Body::empty()).unwrap())
            .await
    }

    /// POST as is: the caller adds the form token.
    pub async fn post(&mut self, path: &str, form: &str) -> Reply {
        let request = Request::post(path)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(form.to_owned()))
            .unwrap();
        self.send(request).await
    }

    /// A form POST with the session token.
    pub async fn submit(&mut self, path: &str, form: &str) -> Reply {
        let form = format!("sessid={}&{form}", self.sessid);
        self.post(path, &form).await
    }

    /// A `multipart/form-data` POST with the session token: fields and files `(field, name, bytes)`.
    pub async fn upload(
        &mut self,
        path: &str,
        fields: &[(&str, &str)],
        files: &[(&str, &str, &[u8])],
    ) -> Reply {
        const B: &str = "bxTestBoundary7f3a";
        let mut body = Vec::new();
        let sessid = self.sessid.clone();
        for (name, value) in
            std::iter::once(("sessid", sessid.as_str())).chain(fields.iter().copied())
        {
            body.extend(
                format!(
                    "--{B}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
                )
                .into_bytes(),
            );
        }
        for (name, filename, data) in files {
            body.extend(
                format!(
                    "--{B}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\n\
                     Content-Type: application/octet-stream\r\n\r\n"
                )
                .into_bytes(),
            );
            body.extend_from_slice(data);
            body.extend(b"\r\n");
        }
        body.extend(format!("--{B}--\r\n").into_bytes());
        let request = Request::post(path)
            .header("content-type", format!("multipart/form-data; boundary={B}"))
            .body(Body::from(body))
            .unwrap();
        self.send(request).await
    }

    async fn send(&mut self, mut request: Request<Body>) -> Reply {
        if let Some(peer) = self.peer {
            request
                .extensions_mut()
                .insert(axum::extract::ConnectInfo(peer));
        }
        if let Some(cookie) = &self.cookie {
            request
                .headers_mut()
                .insert("cookie", cookie.parse().unwrap());
        }
        let router = bystrex_admin::router(self.state.clone()).unwrap();
        let response = router.oneshot(request).await.unwrap();
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .map(|v| v.to_str().unwrap().to_owned())
        };
        let (status, location, set_cookie) =
            (response.status(), header("location"), header("set-cookie"));
        let headers = response.headers().clone();
        if let Some(set) = &set_cookie {
            let pair = set.split(';').next().unwrap_or_default().to_owned();
            self.cookie = if pair.ends_with('=') {
                None
            } else {
                Some(pair)
            };
        }
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body = String::from_utf8_lossy(&bytes).into_owned();
        if let Some(start) = body.find("name=\"sessid\" value=\"") {
            let rest = &body[start + 21..];
            self.sessid = rest[..rest.find('"').unwrap()].to_owned();
        }
        Reply {
            status,
            location,
            set_cookie,
            headers,
            body,
        }
    }
}
