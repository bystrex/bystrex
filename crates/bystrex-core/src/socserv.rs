//! "Social services" (`socialservices`): login
//! through external services via OAuth 2.0. Here are the service list, their settings and the
//! authorization address; exchanging the code for a token and logging the user in is in the admin
//! (`/bitrix/tools/oauth/<name>.php`).
//!
//! Settings are stored as for modules (`settings/modules/socialservices.toml`), application
//! keys in `data/secrets/socialservices.toml`. Option codes are as in Bitrix
//! (`yandex_appid`, `allow_registration`, `group_deny_auth`), values are strings.

use std::collections::BTreeMap;
use std::path::Path;

use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

use crate::package::options::{read_file, secrets_path, values_path, write_file};

pub mod profile;

pub use profile::Profile;

/// Module code.
pub const MODULE: &str = "socialservices";
/// `EXTERNAL_AUTH_ID` of users created by logging in through a service.
pub const EXTERNAL_AUTH_ID: &str = "socservices";
/// Error code "authorization error at the service" (`SOCSERV_AUTHORISATION_ERROR`).
pub const AUTHORISATION_ERROR: u8 = 1;
/// Error code "registration denied" (`SOCSERV_REGISTRATION_DENY`).
pub const REGISTRATION_DENY: u8 = 2;

/// How the service returns the profile for a token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserInfo {
    /// `GET` with the `Authorization: Bearer <token>` header.
    Bearer,
    /// `GET` with the `Authorization: OAuth <token>` header (Yandex).
    OAuthHeader,
    /// `GET` with `?access_token=<token>` (Mail.Ru).
    Query,
    /// `POST` of a `client_id`, `access_token` form (VK ID).
    FormPost,
}

/// An external login service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Provider {
    /// Service `ID`, also the link's `EXTERNAL_AUTH_ID`.
    pub id: &'static str,
    pub name: &'static str,
    /// Handler name: `/bitrix/tools/oauth/<tool>.php`.
    pub tool: &'static str,
    /// Options: application identifier and secret.
    pub client_option: &'static str,
    pub secret_option: &'static str,
    pub client_label: &'static str,
    pub secret_label: &'static str,
    /// Service addresses; empty means from the settings (own server).
    pub authorize_url: &'static str,
    pub token_url: &'static str,
    pub userinfo_url: &'static str,
    pub scope: &'static str,
    /// PKCE (`code_challenge_method=S256`).
    pub pkce: bool,
    pub userinfo: UserInfo,
}

/// Options of an own OAuth 2.0 / OpenID Connect server.
pub const CUSTOM_OPTIONS: [(&str, &str); 4] = [
    ("oauth2_authorize_url", "Authorization endpoint:"),
    ("oauth2_token_url", "Token endpoint:"),
    ("oauth2_userinfo_url", "Userinfo endpoint:"),
    ("oauth2_scope", "Scope:"),
];

/// Services in default order. Addresses are from the services' public documentation.
pub const PROVIDERS: &[Provider] = &[
    Provider {
        id: "YandexOAuth",
        name: "Yandex",
        tool: "yandex",
        client_option: "yandex_appid",
        secret_option: "yandex_appsecret",
        client_label: "App ID:",
        secret_label: "App password:",
        authorize_url: "https://oauth.yandex.ru/authorize",
        token_url: "https://oauth.yandex.ru/token",
        userinfo_url: "https://login.yandex.ru/info?format=json",
        scope: "",
        pkce: false,
        userinfo: UserInfo::OAuthHeader,
    },
    Provider {
        id: "VKontakte",
        name: "VK",
        tool: "vkontakte",
        client_option: "vkontakte_appid",
        secret_option: "vkontakte_appsecret",
        client_label: "App ID:",
        secret_label: "Secure key:",
        authorize_url: "https://id.vk.ru/authorize",
        token_url: "https://id.vk.ru/oauth2/auth",
        userinfo_url: "https://id.vk.ru/oauth2/user_info",
        scope: "email",
        pkce: true,
        userinfo: UserInfo::FormPost,
    },
    Provider {
        id: "GoogleOAuth",
        name: "Google",
        tool: "google",
        client_option: "google_appid",
        secret_option: "google_appsecret",
        client_label: "Client ID:",
        secret_label: "Client secret:",
        authorize_url: "https://accounts.google.com/o/oauth2/v2/auth",
        token_url: "https://oauth2.googleapis.com/token",
        userinfo_url: "https://openidconnect.googleapis.com/v1/userinfo",
        scope: "openid email profile",
        pkce: true,
        userinfo: UserInfo::Bearer,
    },
    Provider {
        id: "MailRu2",
        name: "Mail.Ru",
        tool: "mailru2",
        client_option: "mailru2_client_id",
        secret_option: "mailru2_client_secret",
        client_label: "App ID:",
        secret_label: "Secret:",
        authorize_url: "https://oauth.mail.ru/login",
        token_url: "https://oauth.mail.ru/token",
        userinfo_url: "https://oauth.mail.ru/userinfo",
        scope: "userinfo",
        pkce: false,
        userinfo: UserInfo::Query,
    },
    Provider {
        id: "OAuth2",
        name: "Custom OAuth 2.0 server",
        tool: "oauth2",
        client_option: "oauth2_client_id",
        secret_option: "oauth2_client_secret",
        client_label: "Client ID (client_id):",
        secret_label: "Client secret (client_secret):",
        authorize_url: "",
        token_url: "",
        userinfo_url: "",
        scope: "openid email profile",
        pkce: true,
        userinfo: UserInfo::Bearer,
    },
];

pub fn provider(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.id == id)
}

pub fn provider_by_tool(tool: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.tool == tool)
}

/// Service addresses and keys, ready for the exchange.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    pub provider: &'static Provider,
    pub client_id: String,
    pub secret: String,
    pub authorize_url: String,
    pub token_url: String,
    pub userinfo_url: String,
    pub scope: String,
}

/// Own server address: https, and http only for a local one.
pub fn valid_endpoint(url: &str) -> bool {
    let local = ["http://127.0.0.1", "http://localhost", "http://[::1]"];
    let rest = url
        .strip_prefix("https://")
        .or_else(|| local.iter().find_map(|l| url.strip_prefix(l)));
    rest.is_some_and(|r| !r.is_empty() && !r.contains(char::is_whitespace))
}

/// Module settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    /// All options, including secrets.
    pub values: BTreeMap<String, String>,
}

fn ids(text: &str) -> Vec<i64> {
    text.split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect()
}

/// Options stored in secrets.
fn is_secret(code: &str) -> bool {
    PROVIDERS.iter().any(|p| p.secret_option == code)
}

impl Settings {
    pub fn load(root: &Path) -> Self {
        let mut values = read_file(&values_path(root, MODULE));
        values.extend(read_file(&secrets_path(root, MODULE)));
        Self { values }
    }

    pub fn save(&self, root: &Path) -> std::io::Result<()> {
        let (secret, plain): (BTreeMap<_, _>, BTreeMap<_, _>) = self
            .values
            .clone()
            .into_iter()
            .partition(|(k, _)| is_secret(k));
        write_file(&values_path(root, MODULE), &plain)?;
        write_file(&secrets_path(root, MODULE), &secret)
    }

    pub fn get(&self, code: &str) -> &str {
        self.values.get(code).map_or("", |v| v.trim())
    }

    /// Enabled services in display order (`auth_services`: comma-separated IDs).
    pub fn enabled(&self) -> Vec<&'static Provider> {
        self.get("auth_services")
            .split(',')
            .filter_map(|id| provider(id.trim()))
            .collect()
    }

    /// All services: enabled ones first in order, then the rest.
    pub fn ordered(&self) -> Vec<(&'static Provider, bool)> {
        let on = self.enabled();
        let mut out: Vec<_> = on.iter().map(|p| (*p, true)).collect();
        out.extend(
            PROVIDERS
                .iter()
                .filter(|p| !on.contains(p))
                .map(|p| (p, false)),
        );
        out
    }

    /// The service is enabled and all its fields are filled, as in Bitrix.
    pub fn client(&self, p: &'static Provider) -> Option<Client> {
        if !self.enabled().contains(&p) {
            return None;
        }
        let pick = |own: &str, fixed: &str| {
            if fixed.is_empty() {
                self.get(own).to_owned()
            } else {
                fixed.to_owned()
            }
        };
        let client = Client {
            provider: p,
            client_id: self.get(p.client_option).to_owned(),
            secret: self.get(p.secret_option).to_owned(),
            authorize_url: pick("oauth2_authorize_url", p.authorize_url),
            token_url: pick("oauth2_token_url", p.token_url),
            userinfo_url: pick("oauth2_userinfo_url", p.userinfo_url),
            scope: if p.authorize_url.is_empty() && !self.get("oauth2_scope").is_empty() {
                self.get("oauth2_scope").to_owned()
            } else {
                p.scope.to_owned()
            },
        };
        let urls = [
            &client.authorize_url,
            &client.token_url,
            &client.userinfo_url,
        ];
        let ready = !client.client_id.is_empty()
            && !client.secret.is_empty()
            && urls.iter().all(|u| valid_endpoint(u));
        ready.then_some(client)
    }

    /// Services shown on the site.
    pub fn active(&self) -> Vec<Client> {
        self.enabled()
            .into_iter()
            .filter_map(|p| self.client(p))
            .collect()
    }

    /// "Allow new user registration through social networks". Off by default.
    pub fn allow_registration(&self) -> bool {
        self.get("allow_registration") == "Y"
    }

    /// Groups denied login through services.
    pub fn group_deny_auth(&self) -> Vec<i64> {
        ids(self.get("group_deny_auth"))
    }

    /// Groups denied linking services.
    pub fn group_deny_split(&self) -> Vec<i64> {
        ids(self.get("group_deny_split"))
    }

    /// Groups of new users (`new_user_registration_def_group`).
    pub fn new_user_groups(&self) -> Vec<i64> {
        ids(self.get("new_user_registration_def_group"))
    }
}

fn enc(text: &str) -> String {
    utf8_percent_encode(text, NON_ALPHANUMERIC).to_string()
}

impl Client {
    /// The address the browser goes to: `client_id`, `redirect_uri`,
    /// `response_type=code`, `scope`, `state` and, for PKCE, `code_challenge`.
    pub fn authorize(&self, redirect_uri: &str, state: &str, challenge: Option<&str>) -> String {
        let mut url = format!(
            "{}{}response_type=code&client_id={}&redirect_uri={}&state={}",
            self.authorize_url,
            if self.authorize_url.contains('?') {
                '&'
            } else {
                '?'
            },
            enc(&self.client_id),
            enc(redirect_uri),
            enc(state),
        );
        if !self.scope.is_empty() {
            url.push_str(&format!("&scope={}", enc(&self.scope)));
        }
        if let Some(c) = challenge.filter(|_| self.provider.pkce) {
            url.push_str(&format!(
                "&code_challenge={}&code_challenge_method=S256",
                enc(c)
            ));
        }
        url
    }
}

#[cfg(test)]
mod tests;
