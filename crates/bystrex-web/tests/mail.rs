#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Mail and SMS events: site code raises an event, the sender substitutes
//! fields into active templates and puts mails into `data/mail` (the default transport).

mod common;

use std::time::{Duration, Instant};

use bystrex_core::mail::Letter;
use bystrex_db::mail::{self, Kind, MailEvent, TemplateInput};
use bystrex_web::Mode;
use common::{get, TestSite};
use serde_json::json;

async fn settled(db: &bystrex_db::Db, id: i64) -> MailEvent {
    let started = Instant::now();
    loop {
        let events = mail::recent(db, None, 50).await.unwrap();
        if let Some(event) = events
            .into_iter()
            .find(|e| e.id == id && e.status != "pending")
        {
            return event;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "mail not processed"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn site_code_sends_mail_by_templates() {
    let site = TestSite::new().await;
    std::fs::create_dir_all(site.root().join("local/php_interface")).unwrap();
    // A Bitrix-style form handler: CEvent::Send with fields; the event code,
    // as in Bitrix, is case-insensitive.
    site.write(
        "local/php_interface/feedback.js",
        "bystrex.on(\"before:page.render\", (ctx) => {\n\
           if (ctx.request.path !== \"/about/\") return;\n\
           CEvent.Send(\"Feedback_Form\", \"s1\", { AUTHOR: \"John\", AUTHOR_EMAIL: \"john@example.com\",\n\
             TEXT: \"Do you deliver?\", EMAIL_TO: \"shop@example.com\" });\n\
         });",
    );
    let state = site.state(Mode::Serve).await;
    assert!(
        state.plugin_errors().is_empty(),
        "{:?}",
        state.plugin_errors()
    );
    get(&state, "/about/").await;
    let sent = mail::recent(&site.db, None, 10).await.unwrap();
    assert_eq!(sent.len(), 1);
    let event = settled(&site.db, sent[0].id).await;
    assert_eq!(event.status, "sent", "{:?}", event.last_error);

    // A bundled template: event macros and system fields are substituted.
    let template = &mail::templates(&site.db, Kind::Email, Some("FEEDBACK_FORM"))
        .await
        .unwrap()[0];
    let file = site
        .root()
        .join(format!("data/mail/{}-{}.eml", event.id, template.id));
    let eml = std::fs::read_to_string(&file).unwrap();
    assert!(eml.contains("To: shop@example.com"), "{eml}");
    assert!(eml.contains("From: noreply@localhost"), "{eml}");
    assert!(eml.contains("john@example.com"), "{eml}");
    assert!(
        eml.contains("Do you deliver?") && !eml.contains("#AUTHOR#"),
        "{eml}"
    );

    // An SMS template of the same type: a file in data/sms.
    let sms = mail::save_template(
        &site.db,
        None,
        Kind::Sms,
        &TemplateInput {
            event_code: "FEEDBACK_FORM".into(),
            active: true,
            letter: Letter {
                from: "SHOP".into(),
                to: "+79990000000".into(),
                body: "New message from #AUTHOR#".into(),
                ..Letter::default()
            },
        },
    )
    .await
    .unwrap();
    let id = state
        .send_mail(
            "FEEDBACK_FORM",
            json!({"AUTHOR": "Peter", "EMAIL_TO": "shop@example.com"})
                .as_object()
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(settled(&site.db, id).await.status, "sent");
    let text =
        std::fs::read_to_string(site.root().join(format!("data/sms/{id}-{sms}.txt"))).unwrap();
    assert_eq!(
        text,
        "From: SHOP\nTo: +79990000000\n\nNew message from Peter\n"
    );

    // No templates gives no_template; an invalid address gives failed without a retry.
    let none = state
        .send_mail("USER_INFO", &serde_json::Map::new())
        .await
        .unwrap();
    assert_eq!(settled(&site.db, none).await.status, "no_template");
    mail::delete_template(&site.db, sms).await.unwrap();
    let bad = state
        .send_mail(
            "FEEDBACK_FORM",
            json!({"EMAIL_TO": "not an address"}).as_object().unwrap(),
        )
        .await
        .unwrap();
    let failed = settled(&site.db, bad).await;
    assert_eq!(failed.status, "failed");
    assert!(
        failed
            .last_error
            .as_deref()
            .unwrap_or_default()
            .contains("not an address"),
        "{:?}",
        failed.last_error
    );

    // An invalid event code is an error for the caller and does not get into the queue.
    assert!(state
        .send_mail("feedback form", &serde_json::Map::new())
        .await
        .is_err());
}
