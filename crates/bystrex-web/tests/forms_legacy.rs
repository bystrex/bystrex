#![allow(clippy::unwrap_used, clippy::expect_used)]
//! A previous site's web form after migration: a `form` record gives
//! `forms/<SID>.toml` with the old ID, a migrated
//! `bitrix:form.result.new` call with `WEB_FORM_ID="<ID>"` outputs it, and the migrated
//! `FORM_FILLING_<SID>` mail template gets the question fields and `#RS_…#`, as in
//! Bitrix. Attack: markup in a question name is output as text, a macro in an
//! entered value is not expanded, a foreign `RS_FORM_ID` field does not replace
//! the service one.

mod common;

use axum::http::StatusCode;
use bystrex_db::mail;
use bystrex_web::Mode;
use common::{get, post_form, TestSite};
use serde_json::json;

fn enc(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn legacy_form_call_and_letter_work() {
    let site = TestSite::new().await;
    let records = json!({
        "manifest": {"format": 1, "source": "synthetic"},
        "records": [
            {"kind": "form", "code": "SIMPLE_FORM_1", "id": 3, "name": "Request", "button": "Submit a request",
             "fields": [
                {"code": "SIMPLE_QUESTION_1", "title": "Name <script>alert(1)</script>", "required": true},
                {"code": "SIMPLE_QUESTION_2", "title": "Subject", "type": "select",
                 "options": ["Delivery", "Payment"]}
             ],
             "skipped": ["SIMPLE_QUESTION_3 (file)"]},
            {"kind": "mail_type", "code": "FORM_FILLING_SIMPLE_FORM_1", "name": "Form filled in"},
            {"kind": "mail_template", "xml_id": "message:20", "event": "FORM_FILLING_SIMPLE_FORM_1",
             "from": "#DEFAULT_EMAIL_FROM#", "to": "#DEFAULT_EMAIL_FROM#",
             "subject": "[#RS_FORM_ID#] #RS_FORM_NAME#",
             "body": "Result #RS_RESULT_ID# (#RS_FORM_SID#)\nName: #SIMPLE_QUESTION_1#\nTopic: #SIMPLE_QUESTION_2_RAW#"}
        ]
    });
    let file = site.root().join("forms.json");
    std::fs::write(&file, records.to_string()).unwrap();
    let outcome = bystrex_db::project_import::import_file(&site.db, site.root(), &file, None)
        .await
        .unwrap();
    assert_eq!(outcome.report.error_count, 0, "{:?}", outcome.report.errors);
    assert_eq!(outcome.forms.notes.len(), 1, "{:?}", outcome.forms.notes);
    site.write(
        "pages/contact.html",
        "---\ntitle: Contacts\n---\n\
         {{ block(\"bx:form.result.new\", WEB_FORM_ID=\"3\", SEF_MODE=\"N\", SUCCESS_URL=\"\", \
         CACHE_TYPE=\"A\", CACHE_TIME=\"3600\", CHAIN_ITEM_TEXT=\"\", IGNORE_CUSTOM_TEMPLATE=\"N\") }}",
    );
    let state = site.state(Mode::Serve).await;

    let page = get(&state, "/contact/").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    assert!(
        page.body
            .contains("name=\"WEB_FORM_ID\" value=\"SIMPLE_FORM_1\""),
        "{}",
        page.body
    );
    assert!(page.body.contains("Submit a request"), "{}", page.body);
    assert!(!page.body.contains("<script>alert(1)"), "{}", page.body);

    let body = format!(
        "WEB_FORM_ID=SIMPLE_FORM_1&SIMPLE_QUESTION_1={}&SIMPLE_QUESTION_2={}&RS_FORM_ID=666",
        enc("John #RS_USER_EMAIL#"),
        enc("Payment")
    );
    let sent = post_form(&state, "/contact/", &body).await;
    assert_eq!(sent.status, StatusCode::SEE_OTHER, "{}", sent.body);

    // The mail uses the migrated template; the form did not create its own.
    let templates = mail::templates(
        &site.db,
        mail::Kind::Email,
        Some("FORM_FILLING_SIMPLE_FORM_1"),
    )
    .await
    .unwrap();
    assert_eq!(templates.len(), 1, "{templates:?}");
    state.run_mail().await;
    let event = &mail::recent(&site.db, None, 5).await.unwrap()[0];
    assert_eq!(event.status, "sent", "{:?}", event.last_error);
    let fields = event.fields();
    assert_eq!(fields["RS_FORM_ID"], "3");
    assert_eq!(fields["SIMPLE_QUESTION_2_RAW"], "Payment");
    let eml = std::fs::read_to_string(
        site.root()
            .join(format!("data/mail/{}-{}.eml", event.id, templates[0].id)),
    )
    .unwrap();
    assert!(eml.contains("Name: John #RS_USER_EMAIL#"), "{eml}");
    assert!(eml.contains("Topic: Payment"), "{eml}");
    assert!(eml.contains("(SIMPLE_FORM_1)"), "{eml}");
    assert!(!eml.contains("666"), "{eml}");
}
