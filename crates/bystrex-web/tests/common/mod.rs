#![allow(dead_code)]
//! Shared setup: the sample site + the `fixtures/migrate.json` fixture in an in-memory database.

use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::response::Response;
use bystrex_db::{project_import, Db};
use bystrex_web::{router, AppState, Mode};
use http_body_util::BodyExt;
use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
use tempfile::TempDir;
use tower::ServiceExt;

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
}

impl TestSite {
    /// Turns off the proactive filter: the test checks the handler's own protection
    /// (escaping, sanitizing, path checks) without it.
    pub async fn filter_off(&self) {
        let mut filter = bystrex_db::security_filter::get(&self.db).await.unwrap();
        filter.active = false;
        bystrex_db::security_filter::save(&self.db, &filter)
            .await
            .unwrap();
    }

    /// The sample site from `bystrex init` with the fixture imported.
    pub async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        copy_dir(
            &repo().join("crates/bystrex-cli/templates/site"),
            dir.path(),
        );
        // The /about/ page comes from the fixture; the import would not touch an existing file.
        std::fs::remove_file(dir.path().join("pages/about.md")).unwrap();
        // The fixture has a "Services" infoblock that the sample site lacks.
        let theme = dir.path().join("local/templates/main");
        std::fs::write(
            theme.join("services.html"),
            "{% extends \"layout.html\" %}{% block content %}<h1>{{ seo.h1 }}</h1>\
             {% for item in elements %}<a href=\"{{ item.url }}\">{{ item.name }}</a>{% endfor %}\
             {% endblock %}",
        )
        .unwrap();
        std::fs::write(
            theme.join("services.element.html"),
            "{% extends \"layout.html\" %}{% block content %}<h1>{{ seo.h1 }}</h1>\
             <p>Duration: {{ element.props.DURATION }}</p>{% endblock %}",
        )
        .unwrap();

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
        Self { dir, db }
    }

    /// Plus the "Vacancies" infoblock from `fixtures/filter.json` and a test theme for it.
    pub async fn with_vacancies() -> Self {
        let site = Self::new().await;
        site.write(
            "local/templates/main/vacancies.html",
            "{% extends \"layout.html\" %}{% block content %}\
             <script id=\"dump\" type=\"application/json\">{{ {\
             \"items\": elements | map(attribute=\"code\") | list, \
             \"total\": pagination.total, \"filter\": filter, \"seo\": seo} | tojson }}</script>\
             {% block results %}<ul id=\"items\">{% for e in elements %}<li>{{ e.code }}</li>\
             {% endfor %}</ul>{% endblock %}{% endblock %}",
        );
        site.write(
            "local/templates/main/vacancies.element.html",
            "{{ element.name }}",
        );
        let outcome = project_import::import_file(
            &site.db,
            site.root(),
            &repo().join("fixtures/filter.json"),
            None,
        )
        .await
        .unwrap();
        assert_eq!(outcome.report.error_count, 0, "{:?}", outcome.report.errors);
        site
    }

    pub fn root(&self) -> &Path {
        self.dir.path()
    }

    pub async fn state(&self, mode: Mode) -> AppState {
        AppState::new(self.root(), self.db.clone(), mode)
            .await
            .unwrap()
    }

    pub fn write(&self, rel: &str, text: &str) {
        std::fs::write(self.root().join(rel), text).unwrap();
    }
}

const PATH: &AsciiSet = &CONTROLS.add(b' ').add(b'"').add(b'<').add(b'>');

pub struct Reply {
    pub status: StatusCode,
    pub location: Option<String>,
    pub time_ms: Option<String>,
    pub push_url: Option<String>,
    pub body: String,
}

/// GET at an address written as in the address bar (Cyrillic is encoded here).
pub async fn get(state: &AppState, path: &str) -> Reply {
    get_with(state, path, &[]).await
}

/// GET with request headers.
pub async fn get_with(state: &AppState, path: &str, headers: &[(&str, &str)]) -> Reply {
    let uri = utf8_percent_encode(path, PATH).to_string();
    let mut request = Request::get(uri);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    send(state, request.body(Body::empty()).unwrap()).await
}

/// A form POST (`application/x-www-form-urlencoded`).
pub async fn post_form(state: &AppState, path: &str, form: &str) -> Reply {
    let request = Request::post(utf8_percent_encode(path, PATH).to_string())
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(form.to_owned()))
        .unwrap();
    send(state, request).await
}

async fn send(state: &AppState, request: Request<Body>) -> Reply {
    let response: Response = router(state.clone()).oneshot(request).await.unwrap();
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .map(|v| v.to_str().unwrap().to_owned())
    };
    let (status, location, time_ms, push_url) = (
        response.status(),
        header("location"),
        header("x-bystrex-time-ms"),
        header("hx-push-url"),
    );
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    Reply {
        status,
        location,
        time_ms,
        push_url,
        body: String::from_utf8_lossy(&bytes).into_owned(),
    }
}
