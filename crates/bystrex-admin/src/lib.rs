//! The Bystrex admin section: the `/bitrix/admin/` address and the short `/admin`.
//! The structure of sections, tabs and fields repeats the previous system;
//! the markup, styles and hint texts are our own.

pub mod auth;
pub mod error;
mod exchange;
mod list_settings;
mod login;
mod menu;
mod modules;
mod multipart;
mod pages;
mod panel;
mod params;
pub mod rights;
mod socserv;
mod ui;
mod urls;
mod view;

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{any, get};
use axum::Router;
use bystrex_db::{groups, Db};
use bystrex_web::{AppState, Mode};
use minijinja::{context, Environment};
use tower_http::catch_panic::CatchPanicLayer;

pub use error::AdminError;

use crate::auth::Viewer;
use crate::params::Params;

/// Admin state: site and templates.
#[derive(Clone)]
pub(crate) struct Admin {
    pub app: AppState,
    pub ui: Arc<Environment<'static>>,
    /// Client for the exchange with login services.
    pub http: reqwest::Client,
    /// Running 1C exchange imports.
    pub jobs: Arc<exchange::Jobs>,
}

/// Site router together with the admin: admin system routes go before the storefront.
pub fn router(app: AppState) -> Result<Router, AdminError> {
    let admin = Admin {
        app: app.clone(),
        ui: Arc::new(ui::environment()?),
        http: socserv::exchange::http().map_err(|e| AdminError::Internal(e.to_string()))?,
        jobs: Arc::default(),
    };
    app.set_filter_bypass(Arc::new(FilterBypass));
    let routes = Router::new()
        .route("/admin", get(to_admin))
        .route("/admin/", get(to_admin))
        .route("/bitrix/admin", get(to_admin))
        .route("/bitrix/admin/", any(dispatch))
        .route("/bitrix/admin/bystrex.css", get(css))
        .route("/bitrix/admin/bystrex.js", get(js))
        .route("/bitrix/admin/1c_exchange.php", any(exchange::handle))
        .route("/bitrix/admin/{page}", any(dispatch))
        .route("/bitrix/tools/oauth/{file}", get(socserv::oauth))
        .with_state(admin.clone())
        // Media library upload: the file and the form fields around it.
        .layer(axum::extract::DefaultBodyLimit::max(
            bystrex_core::media::MAX_SIZE + 1024 * 1024,
        ))
        .layer(CatchPanicLayer::new())
        .layer(axum::middleware::from_fn(bystrex_web::hardening::admin))
        .layer(axum::middleware::from_fn_with_state(
            app.clone(),
            bystrex_web::security::layer,
        ));
    let site = bystrex_web::router(app).layer(axum::middleware::from_fn_with_state(
        admin.clone(),
        panel::layer,
    ));
    Ok(routes.merge(site))
}

/// Permission to bypass the proactive filter: a logged-in user with at least
/// `F` on the `security` module and their session token in the request. Without the token
/// a link from another site cannot get past the filter on behalf of the administrator.
struct FilterBypass;

impl bystrex_web::waf::Bypass for FilterBypass {
    fn allows<'a>(
        &'a self,
        state: &'a AppState,
        headers: &'a HeaderMap,
        sessid: Option<&'a str>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + 'a>> {
        Box::pin(async move {
            let Some(sent) = sessid else {
                return false;
            };
            let db = state.db();
            let Ok(Some(viewer)) = auth::viewer(db, headers).await else {
                return false;
            };
            if !auth::same_token(sent, &viewer.csrf) {
                return false;
            }
            groups::module_letter(db, &viewer.groups, bystrex_web::security::MODULE)
                .await
                .is_ok_and(|letter| letter >= FILTER_BYPASS)
        })
    }
}

/// Permission letter "Bypass the proactive filter".
const FILTER_BYPASS: char = 'F';

async fn to_admin() -> Redirect {
    Redirect::to(urls::BASE)
}

fn asset(content_type: &'static str, body: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

async fn css() -> Response {
    asset("text/css; charset=utf-8", ui::CSS)
}

async fn js() -> Response {
    asset("text/javascript; charset=utf-8", ui::JS)
}

/// A request to an admin page.
pub(crate) struct Req {
    pub method: Method,
    /// Page name: `iblock_element_admin.php`; empty means the desktop.
    pub page: String,
    pub uri: Uri,
    pub query: Params,
    pub form: Params,
    /// Files from `multipart/form-data`.
    pub files: Vec<multipart::Upload>,
    pub headers: HeaderMap,
    /// Client address from the protection layer; `None` means unknown.
    pub client: Option<std::net::IpAddr>,
}

impl Req {
    pub fn is_post(&self) -> bool {
        self.method == Method::POST
    }

    /// Address of the current page with parameters.
    pub fn url(&self) -> String {
        self.uri
            .path_and_query()
            .map_or_else(|| urls::BASE.to_owned(), |p| p.as_str().to_owned())
    }
}

async fn dispatch(
    State(admin): State<Admin>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    client: Option<axum::Extension<bystrex_web::security::ClientIp>>,
    body: Bytes,
) -> Response {
    let page = uri
        .path()
        .strip_prefix(urls::BASE)
        .unwrap_or_default()
        .to_owned();
    let multipart = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(multipart::boundary);
    let (form, files) = match (method == Method::POST, multipart) {
        (false, _) => (Params::default(), Vec::new()),
        (true, Some(boundary)) => {
            let (fields, files) = multipart::parse(&body, &boundary);
            (Params(fields), files)
        }
        (true, None) => (Params::parse(&String::from_utf8_lossy(&body)), Vec::new()),
    };
    let req = Req {
        method,
        page,
        query: Params::parse(uri.query().unwrap_or_default()),
        uri,
        form,
        files,
        headers,
        client: client.and_then(|c| c.0 .0),
    };
    let mode = admin.app.mode();
    match handle(&admin, &req).await {
        Ok(response) => response,
        Err(error) => error_page(&admin, mode, &error),
    }
}

/// Whether the user may enter the admin section.
pub(crate) async fn can_enter(
    db: &Db,
    site: &bystrex_web::site::Site,
    viewer: &Viewer,
) -> Result<bool, AdminError> {
    if viewer.is_admin() {
        return Ok(true);
    }
    for module in [
        "main",
        "iblock",
        "fileman",
        "form",
        "highloadblock",
        "security",
    ] {
        if groups::module_letter(db, &viewer.groups, module).await? > groups::DENY {
            return Ok(true);
        }
    }
    if modules::any_access(db, site, viewer).await? {
        return Ok(true);
    }
    for row in bystrex_db::iblocks::list(db).await? {
        if groups::iblock_letter(db, &viewer.groups, row.id).await? >= menu::IBLOCK_PANEL {
            return Ok(true);
        }
    }
    Ok(false)
}

async fn handle(admin: &Admin, req: &Req) -> Result<Response, AdminError> {
    let db = admin.app.db();
    let Some(viewer) = auth::viewer(db, &req.headers).await? else {
        return login::handle(admin, req).await;
    };
    // Logout only with a link from the interface: a foreign page cannot log the
    // user out with an image or a link without the session token.
    if req.query.get("logout") == Some("yes") {
        let sent = req.query.get("sessid").unwrap_or_default();
        if !auth::same_token(sent, &viewer.csrf) {
            return Err(AdminError::BadToken);
        }
        return login::logout(admin, &viewer).await;
    }
    let site = admin.app.site().await;
    if !can_enter(db, &site, &viewer).await? {
        return login::no_access(admin, &viewer);
    }
    if req.is_post() {
        let sent = req.form.get("sessid").unwrap_or_default();
        if !auth::same_token(sent, &viewer.csrf) {
            return Err(AdminError::BadToken);
        }
    }
    let page = pages::Page {
        admin,
        db,
        site: &site,
        viewer: &viewer,
        req,
    };
    pages::route(&page).await
}

pub(crate) fn error_page(admin: &Admin, mode: Mode, error: &AdminError) -> Response {
    let (status, text) = match error {
        AdminError::NotFound => (StatusCode::NOT_FOUND, error.to_string()),
        AdminError::Forbidden => (StatusCode::FORBIDDEN, error.to_string()),
        AdminError::BadToken => (StatusCode::BAD_REQUEST, error.to_string()),
        other => {
            tracing::error!(error = %other, "admin error");
            let text = match mode {
                Mode::Dev => other.to_string(),
                Mode::Serve => "Internal error. Details are in the server log.".to_owned(),
            };
            (StatusCode::INTERNAL_SERVER_ERROR, text)
        }
    };
    let ctx = context! { title => "Error", text => text.clone(), back => urls::BASE };
    match ui::render(&admin.ui, "message.html", ctx) {
        Ok(html) => html_response(status, html),
        Err(_) => (status, text).into_response(),
    }
}

pub(crate) fn html_response(status: StatusCode, html: String) -> Response {
    let mut response = (status, html).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    // The admin is not cached and not opened in a frame of another site.
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert("x-frame-options", HeaderValue::from_static("SAMEORIGIN"));
    headers.insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

/// Redirect after POST.
pub(crate) fn see_other(to: &str) -> Response {
    match HeaderValue::from_str(to) {
        Ok(value) => (StatusCode::SEE_OTHER, [(header::LOCATION, value)]).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
