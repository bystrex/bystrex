#![allow(clippy::unwrap_used, clippy::expect_used)]
//! "Services → Web forms": a form is created in the admin as the
//! `forms/<code>.toml` file, works on the site right away, results are visible in the admin.

mod common;

use axum::http::StatusCode;
use bystrex_core::forms::FormDef;
use bystrex_db::mail::{self, Kind};
use bystrex_db::{forms, groups};
use common::{enc, TestSite};

fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

const EDIT: &str = "/bitrix/admin/form_edit.php?lang=ru";

fn callback(sid: &str, options: &str) -> Vec<(&'static str, String)> {
    vec![
        ("NAME", "Callback request".into()),
        ("SID", sid.into()),
        ("BUTTON", "Waiting for the call".into()),
        ("EMAIL_TO", "manager@example.com".into()),
        ("F_COUNT", "3".into()),
        ("F0_CODE", "PHONE".into()),
        ("F0_TITLE", "Phone".into()),
        ("F0_TYPE", "phone".into()),
        ("F0_REQUIRED", "Y".into()),
        ("F1_CODE", "TIME".into()),
        ("F1_TITLE", "When to call".into()),
        ("F1_TYPE", "select".into()),
        ("F1_OPTIONS", options.into()),
        ("save", "Y".into()),
    ]
}

fn body(pairs: &[(&'static str, String)]) -> String {
    let refs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    form(&refs)
}

#[tokio::test(flavor = "multi_thread")]
async fn web_form_from_admin_to_site_and_back() {
    let site = TestSite::new().await;
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;
    let desk = admin.get("/bitrix/admin/").await;
    for item in ["Web forms", "Form settings", "Results: Feedback"] {
        assert!(desk.body.contains(item), "{item}");
    }
    let list = admin.get("/bitrix/admin/form_list.php?lang=ru").await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert!(list.body.contains("FORM_FILLING_FEEDBACK"), "{}", list.body);

    // A list without options is a file validation error, the file does not remain.
    admin.get(EDIT).await;
    let bad = admin.submit(EDIT, &body(&callback("callback", ""))).await;
    assert_eq!(bad.status, StatusCode::OK);
    assert!(bad.body.contains("options are required"), "{}", bad.body);
    assert!(!site.root().join("forms/callback.toml").exists());

    // A new form: the file, the mail event type and the mail template.
    let saved = admin
        .submit(EDIT, &body(&callback("callback", "Morning; Evening")))
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let text = std::fs::read_to_string(site.root().join("forms/callback.toml")).unwrap();
    let def = FormDef::parse(&text).unwrap();
    assert_eq!(def.fields.len(), 2);
    assert_eq!(def.fields[1].options, ["Morning", "Evening"]);
    let templates = mail::templates(&site.db, Kind::Email, Some("FORM_FILLING_CALLBACK"))
        .await
        .unwrap();
    assert_eq!(templates.len(), 1);
    assert_eq!(templates[0].email_to, "manager@example.com");
    let twice = admin
        .submit(EDIT, &body(&callback("callback", "Morning")))
        .await;
    assert!(twice.body.contains("already exists"), "{}", twice.body);

    // The form works on the site right away: a page with the block and submission.
    std::fs::write(
        site.root().join("pages/callback.html"),
        "---\ntitle: Call\n---\n{{ block(\"bx:form\", name=\"callback\") }}",
    )
    .unwrap();
    site.state.reload().await.unwrap();
    let page = admin.get("/callback/").await;
    assert!(page.body.contains("Waiting for the call"), "{}", page.body);
    let sent = admin
        .post(
            "/callback/",
            &form(&[
                ("WEB_FORM_ID", "callback"),
                ("PHONE", "+7 999 000-00-00"),
                ("TIME", "Evening"),
            ]),
        )
        .await;
    assert_eq!(sent.status, StatusCode::SEE_OTHER, "{}", sent.body);

    // Results in the admin.
    let results_url = "/bitrix/admin/form_result_list.php?lang=ru&WEB_FORM_ID=callback";
    let results = admin.get(results_url).await;
    assert!(
        results.body.contains("+7 999 000-00-00"),
        "{}",
        results.body
    );
    let id = forms::list(&site.db, "callback", 1, 0).await.unwrap()[0].id;
    let shown = admin
        .get(&format!(
            "/bitrix/admin/form_result_view.php?lang=ru&RESULT_ID={id}"
        ))
        .await;
    assert!(shown.body.contains("Evening"), "{}", shown.body);
    let deleted = admin
        .submit(results_url, &format!("row_action=delete:{id}"))
        .await;
    assert_eq!(deleted.status, StatusCode::SEE_OTHER);
    assert_eq!(forms::count(&site.db, "callback").await.unwrap(), 0);

    // Edit: a field is removed, the event field description is updated.
    let edit = "/bitrix/admin/form_edit.php?lang=ru&WEB_FORM_ID=callback";
    let opened = admin.get(edit).await;
    assert!(
        opened.body.contains("FORM_FILLING_CALLBACK"),
        "{}",
        opened.body
    );
    let mut change = callback("", "Morning; Evening");
    change.push(("F1_DEL", "Y".into()));
    let updated = admin.submit(edit, &body(&change)).await;
    assert_eq!(updated.status, StatusCode::SEE_OTHER, "{}", updated.body);
    let kind = mail::event_type(&site.db, "FORM_FILLING_CALLBACK")
        .await
        .unwrap()
        .unwrap();
    assert!(kind.description.contains("#PHONE#") && !kind.description.contains("#TIME#"));

    // "Web forms" module permissions: R views, without permission there is no section.
    let viewers = groups::save(
        &site.db,
        None,
        &groups::GroupInput {
            name: "Forms: view".into(),
            active: true,
            sort: 100,
            ..groups::GroupInput::default()
        },
    )
    .await
    .unwrap();
    groups::set_module_rights(&site.db, viewers, &[("form".into(), "R".into())])
        .await
        .unwrap();
    site.user("viewer", &[viewers]).await;
    let mut viewer = site.login("viewer").await;
    let seen = viewer.get("/bitrix/admin/form_list.php?lang=ru").await;
    assert_eq!(seen.status, StatusCode::OK);
    assert!(!seen.body.contains("Add form"));
    let denied = viewer
        .submit(
            "/bitrix/admin/form_list.php?lang=ru",
            "row_action=delete:callback",
        )
        .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);

    // Deleting a form: the file and the results.
    let list = "/bitrix/admin/form_list.php?lang=ru";
    admin.get(list).await;
    let removed = admin.submit(list, "row_action=delete:callback").await;
    assert_eq!(removed.status, StatusCode::SEE_OTHER, "{}", removed.body);
    assert!(!site.root().join("forms/callback.toml").exists());
}
