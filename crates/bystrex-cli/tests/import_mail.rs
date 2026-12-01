#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Migrating mail and SMS events: `mail_type` and
//! `mail_template` records are written to the database, and a repeated import recognizes a template by `xml_id`
//! and creates no copies. The built-in template for the same event is disabled so the email
//! is not sent twice. Attack: a template with PHP is migrated disabled, a foreign event
//! code and a template without a type are rejected, a path in the code does not pass.

use std::path::Path;
use std::process::ExitCode;

use bystrex_cli::{commands, init};
use bystrex_db::mail::{self, Kind, Template};
use serde_json::{json, Value};

async fn import(dir: &Path, records: Vec<Value>, want: ExitCode) {
    let doc = json!({"manifest": {"format": 1, "source": "test"}, "records": records});
    let file = dir.with_extension("mail.json");
    std::fs::write(&file, doc.to_string()).unwrap();
    assert_eq!(commands::import(dir, &file, false).await.unwrap(), want);
}

async fn templates(dir: &Path, kind: Kind, event: &str) -> Vec<Template> {
    let (project, _) = bystrex_core::Project::load_lenient(dir);
    let db = bystrex_db::Db::open(&project.db_path()).await.unwrap();
    let list = mail::templates(&db, kind, Some(event)).await.unwrap();
    let types = mail::types(&db).await.unwrap();
    db.close().await;
    assert!(types.iter().all(|t| mail::is_code(&t.code)));
    list
}

fn records(subject: &str) -> Vec<Value> {
    vec![
        json!({"kind": "mail_type", "code": "CALLBACK", "name": "Callback request",
               "description": "#PHONE# — phone", "sort": 300}),
        json!({"kind": "mail_type", "code": "NEW_USER", "name": "Registration"}),
        json!({"kind": "mail_template", "xml_id": "message:7", "event": "NEW_USER",
               "from": "#DEFAULT_EMAIL_FROM#", "to": "#EMAIL#", "subject": subject,
               "body": "<p>Login: #LOGIN#</p>", "html": true}),
        json!({"kind": "mail_template", "xml_id": "message:8", "event": "CALLBACK",
               "from": "#DEFAULT_EMAIL_FROM#", "to": "#DEFAULT_EMAIL_FROM#",
               "subject": "Call", "body": "Call back: #PHONE#", "active": false}),
        json!({"kind": "mail_template", "xml_id": "sms:1", "event": "CALLBACK", "type": "sms",
               "from": "Shop", "to": "#PHONE#", "body": "We will call back", "html": true}),
        // PHP in the text is not executed: the template is disabled, with a checklist item.
        json!({"kind": "mail_template", "xml_id": "message:9` ## x", "event": "CALLBACK",
               "subject": "Call", "body": "<?=$arParams['PHONE']?>"}),
        // A form event with a lowercase SID: in Bitrix the code is case-insensitive.
        json!({"kind": "mail_type", "code": "FORM_FILLING_feedback", "name": "Form"}),
        json!({"kind": "mail_template", "xml_id": "message:11", "event": "FORM_FILLING_feedback",
               "subject": "Form", "body": "#NAME#"}),
        // Untrusted input: an event code with a path, a template without a type, an empty key.
        json!({"kind": "mail_type", "code": "../evil", "name": "x"}),
        json!({"kind": "mail_template", "xml_id": "message:10", "event": "NO_SUCH_EVENT"}),
        json!({"kind": "mail_template", "xml_id": " ", "event": "CALLBACK"}),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn mail_events_move_without_duplicates() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("site");
    init::bare(&dir, "https://site.test", "Site").unwrap();
    let builtin = templates(&dir, Kind::Email, "NEW_USER").await;
    assert!(builtin.iter().any(|t| t.active), "{builtin:?}");

    import(&dir, records("Welcome"), ExitCode::FAILURE).await;
    let new_user = templates(&dir, Kind::Email, "NEW_USER").await;
    let active: Vec<_> = new_user.iter().filter(|t| t.active).collect();
    assert_eq!(active.len(), 1, "{new_user:?}");
    assert_eq!(active[0].subject, "Welcome");
    assert!(active[0].body_html);
    let callback = templates(&dir, Kind::Email, "CALLBACK").await;
    assert_eq!(callback.len(), 2, "{callback:?}");
    assert!(callback.iter().all(|t| !t.active), "{callback:?}");
    let form = templates(&dir, Kind::Email, "FORM_FILLING_FEEDBACK").await;
    assert_eq!(form.len(), 1, "{form:?}");
    let sms = templates(&dir, Kind::Sms, "CALLBACK").await;
    assert_eq!((sms.len(), sms[0].email_to.as_str()), (1, "#PHONE#"));
    assert!(!sms[0].body_html, "SMS has no HTML");
    assert!(templates(&dir, Kind::Email, "NO_SUCH_EVENT")
        .await
        .is_empty());

    let checklist = std::fs::read_to_string(dir.join("MIGRATION.md")).unwrap();
    assert!(checklist.contains("## Mail and SMS events"), "{checklist}");
    assert!(checklist.contains("`NEW_USER`"), "{checklist}");
    assert!(checklist.contains("PHP in the text"), "{checklist}");
    assert!(
        !checklist.contains("\n## x") && !checklist.contains("9`"),
        "{checklist}"
    );

    // A repeat updates the same templates.
    import(&dir, records("Hello"), ExitCode::FAILURE).await;
    let again = templates(&dir, Kind::Email, "NEW_USER").await;
    assert_eq!(again.len(), new_user.len());
    assert_eq!(
        again
            .iter()
            .filter(|t| t.active)
            .map(|t| t.subject.as_str())
            .collect::<Vec<_>>(),
        ["Hello"]
    );
    assert_eq!(templates(&dir, Kind::Email, "CALLBACK").await.len(), 2);
}
