//! Your own login, e-mail or password change only with the current password: someone
//! else's open session must not allow taking over the account. Wrong
//! attempts are logged and limited like login attempts.

use bystrex_db::{event_log, users};

use super::Page;
use crate::auth;
use crate::error::AdminError;
use crate::params::Params;

/// Form field with the current password.
pub(crate) const FIELD: &str = "CURRENT_PASSWORD";
const ACTION: &str = "password.failed";
const MAX_FAILURES: i64 = 5;
const WINDOW_MIN: u32 = 10;

/// A form error if a change of your own credentials is not confirmed with the password.
pub(crate) async fn check(
    page: &Page<'_>,
    login: &str,
    email: &str,
    form: &Params,
) -> Result<Option<String>, AdminError> {
    let me = page.viewer.user.id;
    let Some(user) = users::by_id(page.db, me).await? else {
        return Ok(None);
    };
    let new_password = !form.get("NEW_PASSWORD").unwrap_or_default().is_empty();
    if !new_password && login == user.login && email == user.email {
        return Ok(None);
    }
    let hash = users::credentials(page.db, &user.login)
        .await?
        .map(|c| c.password_hash)
        .unwrap_or_default();
    // An account without a password (social login): nothing to confirm with.
    if hash.is_empty() {
        return Ok(None);
    }
    let key = me.to_string();
    if event_log::count_recent(page.db, ACTION, &key, WINDOW_MIN).await? >= MAX_FAILURES {
        return Ok(Some(
            "Too many wrong attempts to enter the current password. Try again in a few minutes."
                .into(),
        ));
    }
    let current = form.get(FIELD).unwrap_or_default().to_owned();
    let ok = tokio::task::spawn_blocking(move || auth::verify_password(&current, &hash))
        .await
        .map_err(|e| AdminError::Internal(e.to_string()))?;
    if ok {
        return Ok(None);
    }
    page.log("main", ACTION, "user", me, "").await?;
    Ok(Some(
        "To change the login, e-mail or password, enter the correct current password.".into(),
    ))
}
