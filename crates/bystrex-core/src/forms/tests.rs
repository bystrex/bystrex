use super::*;

const FORM: &str = r#"
name = "Feedback"
email_to = "shop@example.com"

[[field]]
code = "NAME"
title = "Name"
required = true

[[field]]
code = "EMAIL"
title = "E-mail"
type = "email"

[[field]]
code = "TOPIC"
title = "Topic"
type = "select"
options = ["Delivery", "Payment"]

[[field]]
code = "AGREE"
title = "Consent"
type = "checkbox"
required = true
"#;

#[test]
fn validates_values() {
    let form = FormDef::parse(FORM).unwrap();
    assert!(form.problems().is_empty());
    let errors = form
        .validate(|code| match code {
            "EMAIL" => vec!["not an e-mail".into()],
            "TOPIC" => vec!["Return".into()],
            _ => Vec::new(),
        })
        .unwrap_err();
    assert_eq!(
        errors,
        vec![
            "The \"Name\" field is not filled in.",
            "Invalid value of the \"E-mail\" field.",
            "Invalid value of the \"Topic\" field.",
            "The \"Consent\" field is not filled in.",
        ]
    );
    let fields = form
        .validate(|code| match code {
            "NAME" => vec![" John".into()],
            "TOPIC" => vec!["Payment".into()],
            "AGREE" => vec!["Y".into()],
            _ => Vec::new(),
        })
        .unwrap();
    assert_eq!(fields["NAME"], "John");
    assert_eq!(fields["EMAIL"], "");
    assert_eq!(fields["AGREE"], "Y");
    assert_eq!(event_code("call-back"), "FORM_FILLING_CALL_BACK");
    let letter = form.default_letter("shop@example.com");
    assert!(letter.body.contains("Name: #NAME#"));
    let again = FormDef::parse(&form.to_toml().unwrap()).unwrap();
    assert_eq!(again, form);
}

#[test]
fn simple_checks() {
    assert!(valid_email("a@b.ru") && !valid_email("a@b") && !valid_email("a b@c.ru"));
    assert!(valid_phone("+7 (999) 000-00-00") && !valid_phone("12"));
    assert!(valid_date("2026-11-25") && valid_date("25.11.2026") && !valid_date("25/11"));
    assert!(!is_field_code("bx_hp") && !is_field_code("1A") && is_field_code("NAME_2"));
}
