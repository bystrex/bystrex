#![allow(clippy::unwrap_used, clippy::expect_used)]
//! "Mail and SMS events" (Product settings): event types,
//! mail templates and SMS templates from the admin.

mod common;

use axum::http::StatusCode;
use bystrex_db::groups;
use bystrex_db::mail::{self, Kind};
use common::{enc, TestSite};

fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

#[tokio::test(flavor = "multi_thread")]
async fn mail_types_and_templates_from_admin() {
    let site = TestSite::new().await;
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;
    let desk = admin.get("/bitrix/admin/").await;
    for item in ["Mail templates", "SMS templates", "Event types"] {
        assert!(desk.body.contains(item), "{item}");
    }

    // Templates shipped by default.
    let list = admin.get("/bitrix/admin/message_admin.php?lang=ru").await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert!(list.body.contains("FEEDBACK_FORM"), "{}", list.body);

    // A new event type; a duplicate code is an error.
    let type_edit = "/bitrix/admin/type_edit.php?lang=ru";
    admin.get(type_edit).await;
    let order_type = [
        ("EVENT_NAME", "ORDER_CALLBACK"),
        ("NAME", "Callback order"),
        ("SORT", "400"),
        ("DESCRIPTION", "#PHONE# — phone\n#NAME# — name"),
        ("save", "Y"),
    ];
    let created = admin.submit(type_edit, &form(&order_type)).await;
    assert_eq!(created.status, StatusCode::SEE_OTHER, "{}", created.body);
    let twice = admin.submit(type_edit, &form(&order_type)).await;
    assert!(twice.body.contains("already exists"), "{}", twice.body);

    // A mail template: no recipient is an error; then it is saved.
    let new = "/bitrix/admin/message_edit.php?lang=ru&EVENT_NAME=ORDER_CALLBACK";
    let opened = admin.get(new).await;
    assert!(opened.body.contains("#PHONE# — phone"), "{}", opened.body);
    let mut fields = vec![
        ("ACTIVE", "Y"),
        ("EVENT_NAME", "ORDER_CALLBACK"),
        ("EMAIL_FROM", "#DEFAULT_EMAIL_FROM#"),
        ("EMAIL_TO", ""),
        ("SUBJECT", "#SITE_NAME#: call back #NAME#"),
        ("BODY_TYPE", "text"),
        ("MESSAGE", "Phone: #PHONE#"),
        ("apply", "Y"),
    ];
    let empty = admin.submit(new, &form(&fields)).await;
    assert!(
        empty
            .body
            .contains("The &quot;To&quot; field is not filled in."),
        "{}",
        empty.body
    );
    fields[3].1 = "manager@example.com";
    let saved = admin.submit(new, &form(&fields)).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let edit_url = saved.location.unwrap();
    let shown = admin.get(&edit_url).await;
    // Preview: system fields are substituted, event fields stay macros.
    assert!(
        shown.body.contains("My site: call back #NAME#"),
        "{}",
        shown.body
    );
    let templates = mail::templates(&site.db, Kind::Email, Some("ORDER_CALLBACK"))
        .await
        .unwrap();
    assert_eq!(templates.len(), 1);
    assert_eq!(templates[0].email_to, "manager@example.com");

    // An SMS template of the same type.
    let sms = "/bitrix/admin/sms_template_edit.php?lang=ru";
    admin.get(sms).await;
    let sms_saved = admin
        .submit(
            sms,
            &form(&[
                ("ACTIVE", "Y"),
                ("EVENT_NAME", "ORDER_CALLBACK"),
                ("EMAIL_FROM", "SHOP"),
                ("EMAIL_TO", "#PHONE#"),
                ("MESSAGE", "We will call back within an hour"),
                ("save", "Y"),
            ]),
        )
        .await;
    assert_eq!(
        sms_saved.status,
        StatusCode::SEE_OTHER,
        "{}",
        sms_saved.body
    );
    let sms_list = admin
        .get("/bitrix/admin/sms_template_admin.php?lang=ru&find_type_id=ORDER_CALLBACK")
        .await;
    assert!(sms_list.body.contains("We will call back within an hour"));

    // Deleting a type deletes its templates.
    let types = "/bitrix/admin/type_admin.php?lang=ru";
    admin.get(types).await;
    let deleted = admin
        .submit(types, "row_action=delete:ORDER_CALLBACK")
        .await;
    assert_eq!(deleted.status, StatusCode::SEE_OTHER, "{}", deleted.body);
    assert!(mail::event_type(&site.db, "ORDER_CALLBACK")
        .await
        .unwrap()
        .is_none());
    assert!(mail::templates(&site.db, Kind::Sms, Some("ORDER_CALLBACK"))
        .await
        .unwrap()
        .is_empty());

    // Main module view permission: lists are visible, changes are not allowed.
    let viewers = groups::save(
        &site.db,
        None,
        &groups::GroupInput {
            name: "View".into(),
            active: true,
            sort: 100,
            ..groups::GroupInput::default()
        },
    )
    .await
    .unwrap();
    groups::set_module_rights(&site.db, viewers, &[("main".into(), "R".into())])
        .await
        .unwrap();
    site.user("viewer", &[viewers]).await;
    let mut viewer = site.login("viewer").await;
    let seen = viewer.get("/bitrix/admin/message_admin.php?lang=ru").await;
    assert_eq!(seen.status, StatusCode::OK);
    assert!(!seen.body.contains("Add template"));
    let id = mail::templates(&site.db, Kind::Email, Some("FEEDBACK_FORM"))
        .await
        .unwrap()[0]
        .id;
    let denied = viewer
        .submit(
            &format!("/bitrix/admin/message_edit.php?lang=ru&ID={id}"),
            &form(&[("EVENT_NAME", "FEEDBACK_FORM"), ("save", "Y")]),
        )
        .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
}
