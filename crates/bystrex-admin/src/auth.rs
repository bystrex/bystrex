//! Admin login: passwords (Argon2), sessions in a cookie, the form token.

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::http::{header, HeaderMap};
use bystrex_db::{groups, sessions, users, Db, DbError};
use sha2::{Digest, Sha256};

use crate::error::AdminError;

/// Session cookie name.
pub const COOKIE: &str = "BYSTREX_ADMIN";
/// Session lifetime with "Remember me", in days; without it the cookie lives until the browser closes.
const REMEMBER_DAYS: u32 = 30;
/// Session lifetime without "Remember me", in days (on the server).
const SESSION_DAYS: u32 = 1;
/// Minimum password length.
pub const MIN_PASSWORD: usize = 6;

pub(crate) fn random_hex(bytes: usize) -> Result<String, AdminError> {
    let mut buf = vec![0u8; bytes];
    getrandom::getrandom(&mut buf).map_err(|e| AdminError::Internal(e.to_string()))?;
    Ok(hex(&buf))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Session token hash, as stored in the database.
pub(crate) fn token_hash(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

/// Password hash for storage. A slow operation: call it outside the async thread.
pub fn hash_password(password: &str) -> Result<String, AdminError> {
    let mut salt = [0u8; 16];
    getrandom::getrandom(&mut salt).map_err(|e| AdminError::Internal(e.to_string()))?;
    let salt = SaltString::encode_b64(&salt).map_err(|e| AdminError::Internal(e.to_string()))?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| AdminError::Internal(e.to_string()))
}

/// The password matches the hash. An empty or corrupted hash does not match.
pub fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|parsed| {
        Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok()
    })
}

/// Hashes a password in a separate thread.
pub async fn hash_password_async(password: String) -> Result<String, AdminError> {
    tokio::task::spawn_blocking(move || hash_password(&password))
        .await
        .map_err(|e| AdminError::Internal(e.to_string()))?
}

/// Checks the login and password. `Some(id)` means the user is active, not blocked and the password is correct.
pub async fn check_credentials(
    db: &Db,
    login: &str,
    password: &str,
) -> Result<Option<i64>, DbError> {
    let Some(found) = users::credentials(db, login.trim()).await? else {
        // Response time must not reveal whether such a login exists.
        let password = password.to_owned();
        let _ = tokio::task::spawn_blocking(move || verify_password(&password, DUMMY_HASH)).await;
        return Ok(None);
    };
    let password = password.to_owned();
    let hash = found.password_hash.clone();
    let ok = tokio::task::spawn_blocking(move || verify_password(&password, &hash))
        .await
        .unwrap_or(false);
    Ok((ok && found.active && !found.blocked).then_some(found.id))
}

/// A hash that never matches, to even out the response time.
const DUMMY_HASH: &str =
    "$argon2id$v=19$m=19456,t=2,p=1$c29tZXNhbHRzb21lc2FsdA$Q5CNLCbB2rZ3VGjaHGT7vM2TjzJYjVwP3gKyjYPXlYU";

/// An open session: the cookie value and the `Set-Cookie` header.
pub struct NewSession {
    pub set_cookie: String,
}

/// Opens a user session.
pub async fn open_session(
    db: &Db,
    user: i64,
    remember: bool,
    secure: bool,
) -> Result<NewSession, AdminError> {
    let token = random_hex(32)?;
    let csrf = random_hex(16)?;
    let days = if remember {
        REMEMBER_DAYS
    } else {
        SESSION_DAYS
    };
    sessions::create(db, &token_hash(&token), user, &csrf, days).await?;
    users::touch_login(db, user).await?;
    let max_age = if remember {
        format!("; Max-Age={}", u64::from(REMEMBER_DAYS) * 86_400)
    } else {
        String::new()
    };
    let secure = if secure { "; Secure" } else { "" };
    Ok(NewSession {
        set_cookie: format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax{max_age}{secure}"),
    })
}

/// Cookie of a browser the user has already logged in from.
pub const DEVICE_COOKIE: &str = "BYSTREX_DEVICE";
const DEVICE_DAYS: u32 = 180;

/// Remembers the browser after a successful login; returns the `Set-Cookie` header.
/// An already known browser gets the same token with a new expiry.
pub async fn remember_device(
    db: &Db,
    headers: &HeaderMap,
    user: i64,
) -> Result<String, AdminError> {
    let token = match cookie(headers, DEVICE_COOKIE) {
        Some(t) if sessions::is_device(db, &token_hash(&t), user).await? => t,
        _ => random_hex(32)?,
    };
    sessions::add_device(db, &token_hash(&token), user, DEVICE_DAYS).await?;
    let secure = if is_https(headers) { "; Secure" } else { "" };
    Ok(format!(
        "{DEVICE_COOKIE}={token}; Path={}; HttpOnly; SameSite=Strict; Max-Age={}{secure}",
        crate::urls::BASE,
        u64::from(DEVICE_DAYS) * 86_400
    ))
}

/// The request's browser is a known browser of the user with login `login`.
pub async fn known_device(db: &Db, headers: &HeaderMap, login: &str) -> Result<bool, DbError> {
    let Some(token) = cookie(headers, DEVICE_COOKIE) else {
        return Ok(false);
    };
    let Some(user) = users::credentials(db, login.trim()).await? else {
        return Ok(false);
    };
    sessions::is_device(db, &token_hash(&token), user.id).await
}

/// Header that deletes the session cookie.
pub fn clear_cookie() -> String {
    format!("{COOKIE}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0")
}

/// Session cookie value from the request.
pub fn session_token(headers: &HeaderMap) -> Option<String> {
    cookie(headers, COOKIE)
}

/// Value of cookie `name` from the request; empty counts as missing.
pub fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.to_owned())
        .filter(|v| !v.is_empty())
}

/// The request came over HTTPS (directly or through a proxy).
pub fn is_https(headers: &HeaderMap) -> bool {
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("https"))
}

/// A logged-in user.
#[derive(Debug, Clone)]
pub struct Viewer {
    pub user: users::UserRow,
    /// Groups in effect, including "All users".
    pub groups: Vec<i64>,
    pub csrf: String,
    pub token: String,
}

impl Viewer {
    pub fn is_admin(&self) -> bool {
        self.groups.contains(&groups::ADMINS)
    }
}

/// The user by the session cookie.
pub async fn viewer(db: &Db, headers: &HeaderMap) -> Result<Option<Viewer>, DbError> {
    let Some(token) = session_token(headers) else {
        return Ok(None);
    };
    let Some(session) = sessions::get(db, &token_hash(&token)).await? else {
        return Ok(None);
    };
    let Some(user) = users::by_id(db, session.user_id).await? else {
        return Ok(None);
    };
    let groups = users::active_groups(db, user.id).await?;
    Ok(Some(Viewer {
        user,
        groups,
        csrf: session.csrf,
        token,
    }))
}

/// Closes the session.
pub async fn close_session(db: &Db, token: &str) -> Result<(), DbError> {
    sessions::delete(db, &token_hash(token)).await
}

/// Constant-time token comparison.
pub fn same_token(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_round_trip() {
        let hash = hash_password("secret-123").unwrap_or_default();
        assert!(verify_password("secret-123", &hash));
        assert!(!verify_password("secret-124", &hash));
        assert!(!verify_password("x", ""));
        assert!(!verify_password("x", DUMMY_HASH));
    }
}
