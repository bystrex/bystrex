//! Exchanging the authorization code for a token and requesting the profile from the service.

use std::time::Duration;

use bystrex_core::socserv::{profile, Client, Profile, UserInfo};
use serde_json::Value;

/// Service response timeout (`SOCSERV_DEFAULT_HTTP_TIMEOUT`).
const TIMEOUT: Duration = Duration::from_secs(10);

/// HTTP client for login services.
pub(crate) fn http() -> Result<reqwest::Client, reqwest::Error> {
    reqwest::Client::builder()
        .timeout(TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("Bystrex")
        .build()
}

/// What arrived in the callback.
pub(crate) struct Callback<'a> {
    pub code: &'a str,
    pub redirect_uri: &'a str,
    pub verifier: &'a str,
    /// VK ID sends `device_id`, it must be returned in the exchange.
    pub device_id: Option<&'a str>,
    pub state: &'a str,
}

async fn json(response: reqwest::Response) -> Result<Value, String> {
    let status = response.status();
    let body: Value = response.json().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!(
            "HTTP {status}: {}",
            body.get("error").unwrap_or(&body)
        ));
    }
    Ok(body)
}

/// The user profile by code. An error is text for the log, not for the visitor.
pub(crate) async fn profile(
    http: &reqwest::Client,
    client: &Client,
    cb: &Callback<'_>,
) -> Result<Profile, String> {
    let mut form = vec![
        ("grant_type", "authorization_code"),
        ("code", cb.code),
        ("redirect_uri", cb.redirect_uri),
        ("client_id", client.client_id.as_str()),
        ("client_secret", client.secret.as_str()),
    ];
    if client.provider.pkce {
        form.push(("code_verifier", cb.verifier));
    }
    if let Some(device) = cb.device_id {
        form.extend([("device_id", device), ("state", cb.state)]);
    }
    let token = json(
        http.post(&client.token_url)
            .form(&form)
            .send()
            .await
            .map_err(|e| e.to_string())?,
    )
    .await?;
    let access = token
        .get("access_token")
        .and_then(Value::as_str)
        .ok_or("no access_token in the response")?;
    let request = match client.provider.userinfo {
        UserInfo::Bearer => http.get(&client.userinfo_url).bearer_auth(access),
        UserInfo::OAuthHeader => http
            .get(&client.userinfo_url)
            .header("Authorization", format!("OAuth {access}")),
        UserInfo::Query => http
            .get(&client.userinfo_url)
            .query(&[("access_token", access)]),
        UserInfo::FormPost => http.post(&client.userinfo_url).form(&[
            ("client_id", client.client_id.as_str()),
            ("access_token", access),
        ]),
    };
    let body = json(request.send().await.map_err(|e| e.to_string())?).await?;
    profile::parse(client.provider.id, &body).ok_or_else(|| "no user ID in the profile".into())
}
