//! The `socserv.auth.form` block (`bitrix:socserv.auth.form`): login buttons for external
//! services and an error message after a failed login
//! (`?auth_service_id=…&auth_service_error=1|2`).

use std::path::Path;

use bystrex_core::socserv::{self, Settings, AUTHORISATION_ERROR};
use percent_encoding::{percent_decode_str, utf8_percent_encode, NON_ALPHANUMERIC};
use serde_json::{json, Value};

/// The login handlers path.
const OAUTH_PATH: &str = "/bitrix/tools/oauth/";

fn param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| percent_decode_str(v).decode_utf8_lossy().into_owned())
    })
}

/// Block data: `services` (`id`, `name`, `icon`, `url`) and `error` (text or `null`).
/// `path` and `query` are the current address: the visitor returns here after login.
pub(crate) fn data(root: &Path, path: &str, query: &str) -> Value {
    let back = if query.is_empty() {
        path.to_owned()
    } else {
        format!("{path}?{query}")
    };
    let back = utf8_percent_encode(&back, NON_ALPHANUMERIC).to_string();
    let services: Vec<Value> = Settings::load(root)
        .active()
        .iter()
        .map(|c| {
            json!({
                "id": c.provider.id,
                "name": c.provider.name,
                "icon": c.provider.tool,
                "url": format!("{OAUTH_PATH}{}.php?backurl={back}", c.provider.tool),
            })
        })
        .collect();
    let error = param(query, "auth_service_error").map(|code| {
        let name = param(query, "auth_service_id")
            .and_then(|id| socserv::provider(&id))
            .map_or("external service", |p| p.name);
        if code == AUTHORISATION_ERROR.to_string() {
            format!("Could not sign in with \"{name}\". Try again.")
        } else {
            format!(
                "Sign-in with \"{name}\" is not linked to an account on the site. \
                 Sign in with your login and link the service in your profile."
            )
        }
    });
    json!({ "services": services, "error": error })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_and_errors() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let empty = data(dir.path(), "/login/", "");
        assert_eq!(empty["services"], json!([]));
        assert!(empty["error"].is_null());
        let settings = Settings {
            values: [
                ("auth_services", "YandexOAuth"),
                ("yandex_appid", "id"),
                ("yandex_appsecret", "s"),
            ]
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        };
        settings.save(dir.path()).unwrap_or_else(|e| panic!("{e}"));
        let d = data(
            dir.path(),
            "/login/",
            "auth_service_id=YandexOAuth&auth_service_error=2",
        );
        assert_eq!(
            d["services"][0]["url"],
            "/bitrix/tools/oauth/yandex.php?backurl=%2Flogin%2F%3Fauth%5Fservice%5Fid%3DYandexOAuth%26auth%5Fservice%5Ferror%3D2"
        );
        assert!(d["error"]
            .as_str()
            .unwrap_or_default()
            .contains("\"Yandex\""));
    }
}
