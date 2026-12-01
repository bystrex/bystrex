use serde_json::json;

use super::*;

fn settings(pairs: &[(&str, &str)]) -> Settings {
    Settings {
        values: pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
    }
}

#[test]
fn active_only_when_filled() {
    let s = settings(&[
        ("auth_services", "GoogleOAuth,YandexOAuth,Nope"),
        ("yandex_appid", "app"),
        ("yandex_appsecret", "secret"),
        ("google_appid", "app"),
    ]);
    let enabled: Vec<&str> = s.enabled().iter().map(|p| p.id).collect();
    assert_eq!(enabled, ["GoogleOAuth", "YandexOAuth"]);
    // Google without a secret is not shown, as in Bitrix.
    let active: Vec<&str> = s.active().iter().map(|c| c.provider.id).collect();
    assert_eq!(active, ["YandexOAuth"]);
    let ordered: Vec<(&str, bool)> = s.ordered().iter().map(|(p, on)| (p.id, *on)).collect();
    assert_eq!(
        ordered[..3],
        [
            ("GoogleOAuth", true),
            ("YandexOAuth", true),
            ("VKontakte", false)
        ]
    );
    assert!(!s.allow_registration());
}

#[test]
fn custom_server_needs_safe_urls() {
    let mut s = settings(&[
        ("auth_services", "OAuth2"),
        ("oauth2_client_id", "bx"),
        ("oauth2_client_secret", "s"),
        ("oauth2_authorize_url", "https://sso.example.com/auth"),
        ("oauth2_token_url", "http://127.0.0.1:9000/token"),
        ("oauth2_userinfo_url", "http://sso.example.com/me"),
    ]);
    assert!(
        s.active().is_empty(),
        "http to an external address is not accepted"
    );
    s.values.insert(
        "oauth2_userinfo_url".into(),
        "https://sso.example.com/me".into(),
    );
    s.values.insert("oauth2_scope".into(), "openid".into());
    let client = &s.active()[0];
    assert_eq!(client.scope, "openid");
    let url = client.authorize(
        "https://site.example/bitrix/tools/oauth/oauth2.php",
        "abc",
        Some("ch"),
    );
    assert_eq!(
        url,
        "https://sso.example.com/auth?response_type=code&client_id=bx\
         &redirect_uri=https%3A%2F%2Fsite%2Eexample%2Fbitrix%2Ftools%2Foauth%2Foauth2%2Ephp\
         &state=abc&scope=openid&code_challenge=ch&code_challenge_method=S256"
    );
}

#[test]
fn yandex_without_pkce() {
    let s = settings(&[
        ("auth_services", "YandexOAuth"),
        ("yandex_appid", "id1"),
        ("yandex_appsecret", "s"),
    ]);
    let url = s.active()[0].authorize(
        "https://e.ru/bitrix/tools/oauth/yandex.php",
        "st",
        Some("ch"),
    );
    assert!(url.starts_with("https://oauth.yandex.ru/authorize?response_type=code&client_id=id1"));
    assert!(
        !url.contains("code_challenge") && !url.contains("scope"),
        "{url}"
    );
}

#[test]
fn profiles_like_bitrix() {
    let ya = json!({"id": "1000", "login": "ivan", "first_name": "", "last_name": "P",
                    "default_email": "", "emails": ["i@example.ru"]});
    let p = profile::parse("YandexOAuth", &ya).unwrap();
    assert_eq!(
        (p.login.as_str(), p.name.as_str(), p.email.as_str()),
        ("YA_1000", "ivan", "i@example.ru")
    );
    let vk = json!({"user": {"user_id": 42, "first_name": "Anna", "last_name": "K", "email": ""}});
    let p = profile::parse("VKontakte", &vk).unwrap();
    assert_eq!((p.login.as_str(), p.xml_id.as_str()), ("VKuser42", "42"));
    let g = json!({"sub": "117", "given_name": "A", "family_name": "B", "email": "a@example.com"});
    assert_eq!(profile::parse("GoogleOAuth", &g).unwrap().login, "G_117");
    let m = json!({"id": "9", "email": "u@example.ru", "first_name": "U"});
    let p = profile::parse("MailRu2", &m).unwrap();
    assert_eq!(
        (p.login.as_str(), p.xml_id.as_str()),
        ("u@example.ru", "u@example.ru")
    );
    assert_eq!(
        profile::parse("OAuth2", &json!({"sub": "x"}))
            .unwrap()
            .login,
        "OAUTH_x"
    );
    assert!(profile::parse("GoogleOAuth", &json!({"email": "a@example.com"})).is_none());
}

#[test]
fn settings_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let s = settings(&[
        ("auth_services", "YandexOAuth"),
        ("yandex_appid", "id"),
        ("yandex_appsecret", "top"),
        ("group_deny_auth", "1, 5"),
    ]);
    s.save(dir.path()).unwrap();
    let plain =
        std::fs::read_to_string(dir.path().join("settings/modules/socialservices.toml")).unwrap();
    assert!(
        !plain.contains("top"),
        "the secret is not in settings/: {plain}"
    );
    let back = Settings::load(dir.path());
    assert_eq!(back, s);
    assert_eq!(back.group_deny_auth(), [1, 5]);
}
