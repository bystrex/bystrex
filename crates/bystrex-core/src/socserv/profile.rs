//! Profile from the service response: external ID (`XML_ID`), login, name, e-mail.
//! Logins are as in Bitrix (`YA_<id>`, `VKuser<id>`, `G_<id>`, e-mail for Mail.Ru),
//! so migrated users log into their own accounts.

use serde_json::Value;

/// A service user.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    /// User ID at the service.
    pub xml_id: String,
    pub login: String,
    pub email: String,
    pub name: String,
    pub last_name: String,
}

fn text(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.trim().to_owned(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// Profile from the JSON response of service `provider_id`; `None` means no user ID.
pub fn parse(provider_id: &str, json: &Value) -> Option<Profile> {
    let p = match provider_id {
        "YandexOAuth" => {
            let id = text(json, "id");
            let first = text(json, "first_name");
            Profile {
                login: format!("YA_{id}"),
                email: Some(text(json, "default_email"))
                    .filter(|e| !e.is_empty())
                    .or_else(|| {
                        json.get("emails")
                            .and_then(Value::as_array)
                            .and_then(|a| a.first())
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                    })
                    .unwrap_or_default(),
                // An empty name falls back to the Yandex login.
                name: if first.is_empty() {
                    text(json, "login")
                } else {
                    first
                },
                last_name: text(json, "last_name"),
                xml_id: id,
            }
        }
        "VKontakte" => {
            let user = json.get("user").unwrap_or(json);
            let id = text(user, "user_id");
            Profile {
                login: format!("VKuser{id}"),
                email: text(user, "email"),
                name: text(user, "first_name"),
                last_name: text(user, "last_name"),
                xml_id: id,
            }
        }
        "GoogleOAuth" => {
            let id = text(json, "sub");
            Profile {
                login: format!("G_{id}"),
                email: text(json, "email"),
                name: text(json, "given_name"),
                last_name: text(json, "family_name"),
                xml_id: id,
            }
        }
        "MailRu2" => {
            let email = text(json, "email");
            Profile {
                login: email.clone(),
                xml_id: email.clone(),
                email,
                name: text(json, "first_name"),
                last_name: text(json, "last_name"),
            }
        }
        _ => {
            // OpenID Connect: standard profile fields.
            let id = text(json, "sub");
            Profile {
                login: format!("OAUTH_{id}"),
                email: text(json, "email"),
                name: text(json, "given_name"),
                last_name: text(json, "family_name"),
                xml_id: id,
            }
        }
    };
    (!p.xml_id.is_empty()).then_some(p)
}
