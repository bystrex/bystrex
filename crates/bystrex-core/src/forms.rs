//! Web forms: `forms/<code>.toml` describes the fields, results are stored in the database.
//! A filled form fires the mail event `FORM_FILLING_<CODE>`, as in
//! the previous system, and the email goes out using its templates.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::diag::Diagnostic;
use crate::mail::{Fields, Letter};
use crate::project::{list_files, rel, toml_diag};

/// Forms folder from the project root.
pub const DIR: &str = "forms";
/// The longest field value, in characters.
pub const MAX_VALUE: usize = 10_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    #[default]
    Text,
    Textarea,
    Email,
    Phone,
    Number,
    Date,
    Select,
    Radio,
    Checkbox,
    Hidden,
}

impl FieldKind {
    pub const ALL: [(FieldKind, &'static str, &'static str); 10] = [
        (FieldKind::Text, "text", "String"),
        (FieldKind::Textarea, "textarea", "Text"),
        (FieldKind::Email, "email", "E-mail"),
        (FieldKind::Phone, "phone", "Phone"),
        (FieldKind::Number, "number", "Number"),
        (FieldKind::Date, "date", "Date"),
        (FieldKind::Select, "select", "List"),
        (FieldKind::Radio, "radio", "Radio buttons"),
        (FieldKind::Checkbox, "checkbox", "Checkboxes"),
        (FieldKind::Hidden, "hidden", "Hidden field"),
    ];

    pub fn as_str(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(k, _, _)| *k == self)
            .map_or("text", |(_, s, _)| s)
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|(_, s, _)| *s == text)
            .map(|(k, _, _)| *k)
    }

    fn has_options(self) -> bool {
        matches!(self, FieldKind::Select | FieldKind::Radio)
    }
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FormField {
    /// Field name and the `#CODE#` macro in the email.
    pub code: String,
    pub title: String,
    #[serde(default, rename = "type")]
    pub kind: FieldKind,
    #[serde(default, skip_serializing_if = "is_false")]
    pub required: bool,
    /// Options for a list, radio buttons and checkboxes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FormDef {
    pub name: String,
    /// Form ID on the previous site: a migrated call with `WEB_FORM_ID="<ID>"`
    /// finds the form by it, emails get it in `#RS_FORM_ID#`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button: Option<String>,
    /// Text after submission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub success: Option<String>,
    /// Where to send results: the email template is created with this address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email_to: Option<String>,
    #[serde(default, rename = "field")]
    pub fields: Vec<FormField>,
}

/// Form code: Latin letters, digits, `_` and `-`; it is also the file name.
pub fn is_code(code: &str) -> bool {
    crate::menu::is_name(code)
}

/// Field code: Latin letters, digits and `_`, not starting with a digit, not `bx_…` (internal).
pub fn is_field_code(code: &str) -> bool {
    code.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && code.len() <= 50
        && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !code.to_ascii_lowercase().starts_with("bx_")
}

/// A form by code or, like `WEB_FORM_ID` in Bitrix, by the previous numeric ID.
pub fn find<'a>(forms: &'a BTreeMap<String, FormDef>, key: &str) -> Option<(&'a str, &'a FormDef)> {
    let key = key.trim();
    if let Some((code, form)) = forms.get_key_value(key) {
        return Some((code.as_str(), form));
    }
    let id: i64 = key.parse().ok()?;
    forms
        .iter()
        .find(|(_, f)| f.id == Some(id))
        .map(|(code, form)| (code.as_str(), form))
}

/// The form's mail event: `FORM_FILLING_<CODE>`.
pub fn event_code(code: &str) -> String {
    format!(
        "FORM_FILLING_{}",
        code.to_ascii_uppercase().replace('-', "_")
    )
}

fn valid_email(text: &str) -> bool {
    match text.split_once('@') {
        Some((user, host)) => {
            !user.is_empty()
                && host.contains('.')
                && !host.starts_with('.')
                && !host.ends_with('.')
                && !text
                    .chars()
                    .any(|c| c.is_whitespace() || matches!(c, ',' | ';' | '<' | '>'))
        }
        None => false,
    }
}

fn valid_phone(text: &str) -> bool {
    let digits = text.chars().filter(char::is_ascii_digit).count();
    (5..=15).contains(&digits)
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '+' | ' ' | '-' | '(' | ')'))
}

fn valid_date(text: &str) -> bool {
    let parts: Vec<&str> = text.split(['-', '.']).collect();
    let numeric = parts
        .iter()
        .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
    numeric
        && parts.len() == 3
        && (parts[0].len() == 4 && text.contains('-') || parts[2].len() == 4 && text.contains('.'))
}

impl FormDef {
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        Ok(format!(
            "# Web form. Edit the file by hand or in the admin: Services → Web forms.\n\
             # Output on a page: {{{{ block(\"bx:form\", name=\"<code>\") }}}}\n\n{}",
            toml::to_string(self)?
        ))
    }

    pub fn button(&self) -> &str {
        self.button.as_deref().unwrap_or("Submit")
    }

    pub fn success(&self) -> &str {
        self.success
            .as_deref()
            .unwrap_or("Thank you! The form has been sent.")
    }

    /// Form description errors.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.name.trim().is_empty() {
            out.push("name: the form name is required".to_owned());
        }
        for (i, f) in self.fields.iter().enumerate() {
            if !is_field_code(&f.code) {
                out.push(format!(
                    "field \"{}\": the code is Latin letters, digits and _, not starting with a digit and not bx_",
                    f.code
                ));
            }
            if self.fields[..i].iter().any(|o| o.code == f.code) {
                out.push(format!("field \"{}\" is described twice", f.code));
            }
            if f.kind.has_options() && f.options.is_empty() {
                out.push(format!(
                    "field \"{}\": options are required for a list",
                    f.code
                ));
            }
        }
        out
    }

    /// Checks submitted values: `input(code)` gives all values of a field.
    /// Returns fields for the email and the result, or error texts.
    pub fn validate(&self, input: impl Fn(&str) -> Vec<String>) -> Result<Fields, Vec<String>> {
        let mut fields = Fields::new();
        let mut errors = Vec::new();
        for f in &self.fields {
            let values: Vec<String> = input(&f.code)
                .into_iter()
                .map(|v| v.replace("\r\n", "\n").trim().to_owned())
                .filter(|v| !v.is_empty())
                .collect();
            let title = &f.title;
            if values.is_empty() {
                if f.required {
                    errors.push(format!("The “{title}” field is not filled in."));
                }
                let empty = match f.kind {
                    FieldKind::Checkbox if !f.options.is_empty() => Value::Array(Vec::new()),
                    FieldKind::Checkbox => "N".into(),
                    FieldKind::Hidden => f.default.clone().unwrap_or_default().into(),
                    _ => "".into(),
                };
                fields.insert(f.code.clone(), empty);
                continue;
            }
            if values.iter().any(|v| v.chars().count() > MAX_VALUE) {
                errors.push(format!(
                    "The “{title}” field is longer than {MAX_VALUE} characters."
                ));
                continue;
            }
            let first = values[0].clone();
            let bad = match f.kind {
                FieldKind::Email => !valid_email(&first),
                FieldKind::Phone => !valid_phone(&first),
                FieldKind::Number => first.replace(',', ".").parse::<f64>().is_err(),
                FieldKind::Date => !valid_date(&first),
                FieldKind::Select | FieldKind::Radio => !f.options.contains(&first),
                FieldKind::Checkbox if !f.options.is_empty() => {
                    values.iter().any(|v| !f.options.contains(v))
                }
                _ => false,
            };
            if bad {
                errors.push(format!("Invalid value of the “{title}” field."));
                continue;
            }
            let value = match f.kind {
                FieldKind::Checkbox if !f.options.is_empty() => {
                    Value::Array(values.into_iter().map(Value::from).collect())
                }
                FieldKind::Checkbox => "Y".into(),
                _ => first.into(),
            };
            fields.insert(f.code.clone(), value);
        }
        if errors.is_empty() {
            Ok(fields)
        } else {
            Err(errors)
        }
    }

    /// Field descriptions for the mail event type.
    pub fn mail_description(&self) -> String {
        let mut lines: Vec<String> = self
            .fields
            .iter()
            .map(|f| format!("#{}# — {}", f.code, f.title))
            .collect();
        lines.push("#RESULT_ID# — result number".into());
        lines.push("#FORM_NAME# — form name".into());
        lines.join("\n")
    }

    /// Email template about a new result.
    pub fn default_letter(&self, email_to: &str) -> Letter {
        let mut body = format!("Web form “{}” was filled in.\n\n", self.name);
        for f in self.fields.iter().filter(|f| f.kind != FieldKind::Hidden) {
            body.push_str(&format!("{}: #{}#\n", f.title, f.code));
        }
        body.push_str("\nResult No. #RESULT_ID#");
        Letter {
            from: "#DEFAULT_EMAIL_FROM#".into(),
            to: email_to.to_owned(),
            subject: format!("#SITE_NAME#: {}", self.name),
            body,
            ..Letter::default()
        }
    }
}

/// Reads `forms/*.toml`.
pub fn load(root: &Path, diags: &mut Vec<Diagnostic>) -> BTreeMap<String, FormDef> {
    let dir = root.join(DIR);
    let mut out = BTreeMap::new();
    for path in list_files(&dir, &["toml"]) {
        let file = rel(&path, root);
        let name = rel(&path, &dir);
        let code = name.strip_suffix(".toml").unwrap_or(&name).to_owned();
        if !is_code(&code) {
            diags.push(Diagnostic::error(
                "BX501",
                file,
                "form file name: Latin letters, digits, _ and -",
            ));
            continue;
        }
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => {
                diags.push(Diagnostic::error(
                    "BX501",
                    file,
                    format!("the file cannot be read: {e}"),
                ));
                continue;
            }
        };
        match FormDef::parse(&text) {
            Ok(form) => {
                for problem in form.problems() {
                    diags.push(Diagnostic::error("BX502", file.clone(), problem));
                }
                out.insert(code, form);
            }
            Err(e) => diags.push(toml_diag("BX501", &file, &text, &e)),
        }
    }
    out
}

#[cfg(test)]
mod tests;
