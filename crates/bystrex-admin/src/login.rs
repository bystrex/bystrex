//! Login form, logout and access denied.

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use bystrex_db::event_log::{self, Entry};
use minijinja::context;

use crate::auth::{self, Viewer};
use crate::error::AdminError;
use crate::{html_response, ui, urls, Admin, Req};

/// Failed attempts within the window after which login by this name is temporarily closed.
/// The lockout does not apply to a browser the user has already logged in from: otherwise
/// anyone could lock out the administrator by typing a wrong password for their login.
/// Such a browser has its own failure counter.
const MAX_FAILURES: i64 = 10;
const FAILURE_WINDOW_MIN: u32 = 10;
const FAILED: &str = "login.failed";
const DEVICE_FAILED: &str = "login.failed.device";

/// Key of a browser's failure counter: the start of its token hash.
fn device_key(req: &Req) -> Option<String> {
    auth::cookie(&req.headers, auth::DEVICE_COOKIE).map(|t| auth::token_hash(&t)[..16].to_owned())
}

async fn locked(admin: &Admin, req: &Req, login: &str, key: &str) -> Result<bool, AdminError> {
    let db = admin.app.db();
    if event_log::count_recent(db, FAILED, key, FAILURE_WINDOW_MIN).await? < MAX_FAILURES {
        return Ok(false);
    }
    let Some(device) = device_key(req) else {
        return Ok(true);
    };
    if !auth::known_device(db, &req.headers, login).await? {
        return Ok(true);
    }
    Ok(
        event_log::count_recent(db, DEVICE_FAILED, &device, FAILURE_WINDOW_MIN).await?
            >= MAX_FAILURES,
    )
}

fn form(
    admin: &Admin,
    status: StatusCode,
    login: &str,
    error: Option<&str>,
) -> Result<Response, AdminError> {
    let ctx = context! { title => "Sign in", login => login, error => error };
    Ok(html_response(
        status,
        ui::render(&admin.ui, "login.html", ctx)?,
    ))
}

/// Without a session: the login form or a login attempt.
pub(crate) async fn handle(admin: &Admin, req: &Req) -> Result<Response, AdminError> {
    if !(req.is_post() && req.form.has("AUTH_FORM")) {
        return form(admin, StatusCode::OK, "", None);
    }
    let db = admin.app.db();
    let login = req.form.text("USER_LOGIN");
    let password = req.form.get("USER_PASSWORD").unwrap_or_default();
    let key = login.to_lowercase();
    let limit = admin.app.site().await.project.config.security.login_limit;
    if !admin.app.allow("login", req.client, limit).await {
        let text = "Too many sign-in attempts from your address. Try again in a minute.";
        return form(admin, StatusCode::TOO_MANY_REQUESTS, &login, Some(text));
    }
    if locked(admin, req, &login, &key).await? {
        let text = "Too many failed sign-in attempts. Try again in a few minutes.";
        return form(admin, StatusCode::TOO_MANY_REQUESTS, &login, Some(text));
    }
    let Some(user) = auth::check_credentials(db, &login, password).await? else {
        event_log::push(
            db,
            &Entry {
                module: "main",
                action: FAILED,
                object_kind: "user",
                object_id: key,
                ..Entry::default()
            },
        )
        .await?;
        if let Some(device) = device_key(req) {
            event_log::push(
                db,
                &Entry {
                    module: "main",
                    action: DEVICE_FAILED,
                    object_kind: "device",
                    object_id: device,
                    ..Entry::default()
                },
            )
            .await?;
        }
        return form(
            admin,
            StatusCode::OK,
            &login,
            Some("Wrong login or password."),
        );
    };
    let remember = req.form.flag("USER_REMEMBER");
    let session = auth::open_session(db, user, remember, auth::is_https(&req.headers)).await?;
    event_log::push(
        db,
        &Entry {
            user_id: Some(user),
            module: "main",
            action: "login",
            object_kind: "user",
            object_id: user.to_string(),
            ..Entry::default()
        },
    )
    .await?;
    let device = auth::remember_device(db, &req.headers, user).await?;
    let mut response = crate::see_other(&req.url());
    for cookie in [&session.set_cookie, &device] {
        if let Ok(value) = HeaderValue::from_str(cookie) {
            response.headers_mut().append(header::SET_COOKIE, value);
        }
    }
    Ok(response)
}

pub(crate) async fn logout(admin: &Admin, viewer: &Viewer) -> Result<Response, AdminError> {
    auth::close_session(admin.app.db(), &viewer.token).await?;
    let mut response = crate::see_other(urls::BASE);
    if let Ok(value) = HeaderValue::from_str(&auth::clear_cookie()) {
        response.headers_mut().insert(header::SET_COOKIE, value);
    }
    Ok(response)
}

pub(crate) fn no_access(admin: &Admin, viewer: &Viewer) -> Result<Response, AdminError> {
    let ctx = context! {
        title => "Access denied",
        text => format!(
            "User {} has no access to the admin area.",
            viewer.user.login
        ),
        back => format!("{}?logout=yes&sessid={}", urls::BASE, viewer.csrf),
        back_title => "Sign out",
    };
    Ok(html_response(
        StatusCode::FORBIDDEN,
        ui::render(&admin.ui, "message.html", ctx)?,
    ))
}
