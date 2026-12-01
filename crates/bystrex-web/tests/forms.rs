#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Web forms: `forms/<code>.toml`, the `bx:form` block, POST submission to the page,
//! the result in the database and the `FORM_FILLING_<CODE>` mail.

mod common;

use axum::http::StatusCode;
use bystrex_db::mail::{self, Kind};
use bystrex_db::{forms, queue};
use bystrex_web::Mode;
use common::{get, post_form, TestSite};

#[tokio::test(flavor = "multi_thread")]
async fn feedback_form_saves_result_and_sends_mail() {
    let site = TestSite::new().await;
    // A form event handler; an error keeps the event in the queue, so it is visible.
    std::fs::create_dir_all(site.root().join("local/php_interface")).unwrap();
    site.write(
        "local/php_interface/form.js",
        "bystrex.on(\"after:form.result.add\", (ctx) => {\n\
           throw new Error(`form ${ctx.form}: ${ctx.fields.NAME}, No. ${ctx.result_id}`);\n\
         });",
    );
    let state = site.state(Mode::Serve).await;
    assert!(
        state.plugin_errors().is_empty(),
        "{:?}",
        state.plugin_errors()
    );

    // The sample site form is output with the built-in template.
    let page = get(&state, "/feedback/").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    assert!(
        page.body
            .contains("name=\"WEB_FORM_ID\" value=\"feedback\""),
        "{}",
        page.body
    );
    assert!(page.body.contains("name=\"bx_hp\""));
    assert!(page.body.contains("<textarea"));

    // Errors: the same page, error texts and entered values.
    let bad = post_form(
        &state,
        "/feedback/",
        "WEB_FORM_ID=feedback&NAME=John&EMAIL=not-mail&MESSAGE=",
    )
    .await;
    assert_eq!(bad.status, StatusCode::OK, "{}", bad.body);
    assert!(
        bad.body
            .contains("Invalid value of the &quot;E-mail&quot; field."),
        "{}",
        bad.body
    );
    assert!(bad
        .body
        .contains("The &quot;Message&quot; field is not filled in."));
    assert!(bad.body.contains("value=\"John\""), "{}", bad.body);
    assert_eq!(forms::count(&site.db, "feedback").await.unwrap(), 0);

    // A bot filled the honeypot: the response is as on success, but nothing is saved.
    let robot = post_form(
        &state,
        "/feedback/",
        "WEB_FORM_ID=feedback&NAME=x&EMAIL=a%40b.ru&MESSAGE=spam&bx_hp=http",
    )
    .await;
    assert_eq!(robot.status, StatusCode::SEE_OTHER);
    assert_eq!(forms::count(&site.db, "feedback").await.unwrap(), 0);

    // Success: the result, the templated mail, the event, a redirect to addok.
    let ok = post_form(
        &state,
        "/feedback/",
        "WEB_FORM_ID=feedback&NAME=John&EMAIL=john%40example.com\
         &MESSAGE=Do+you+deliver%3F",
    )
    .await;
    assert_eq!(ok.status, StatusCode::SEE_OTHER, "{}", ok.body);
    let to = ok.location.unwrap();
    assert_eq!(to, "/feedback/?WEB_FORM_ID=feedback&formresult=addok");
    let done = get(&state, &to).await;
    assert!(
        done.body.contains("Thank you! We will reply"),
        "{}",
        done.body
    );
    assert!(!done.body.contains("<form method=\"post\""));

    let results = forms::list(&site.db, "feedback", 10, 0).await.unwrap();
    assert_eq!(results.len(), 1);
    let fields = results[0].fields();
    assert_eq!(fields["NAME"], "John");
    assert_eq!(fields["MESSAGE"], "Do you deliver?");

    let templates = mail::templates(&site.db, Kind::Email, Some("FORM_FILLING_FEEDBACK"))
        .await
        .unwrap();
    assert_eq!(
        templates.len(),
        1,
        "the mail template is created on the first result"
    );
    state.run_mail().await;
    let event = &mail::recent(&site.db, None, 5).await.unwrap()[0];
    assert_eq!(event.event_code, "FORM_FILLING_FEEDBACK");
    assert_eq!(event.status, "sent", "{:?}", event.last_error);
    let eml = std::fs::read_to_string(
        site.root()
            .join(format!("data/mail/{}-{}.eml", event.id, templates[0].id)),
    )
    .unwrap();
    assert!(eml.contains("Name: John"), "{eml}");
    assert!(
        eml.contains(&format!("Result No. {}", results[0].id)),
        "{eml}"
    );
    let started = std::time::Instant::now();
    let handled = loop {
        let rows = queue::all(&site.db, 10).await.unwrap();
        if let Some(row) = rows.iter().find(|r| r.attempts > 0) {
            break row.clone();
        }
        assert!(
            started.elapsed().as_secs() < 5,
            "the form event was not processed"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    assert_eq!(handled.name, "after:form.result.add");
    let error = handled.last_error.unwrap_or_default();
    let expected = format!("form feedback: John, No. {}", results[0].id);
    assert!(error.contains(&expected), "{error}");

    // A submission from a foreign site is rejected.
    let request = axum::http::Request::post("/feedback/")
        .header("content-type", "application/x-www-form-urlencoded")
        .header("host", "localhost")
        .header("origin", "https://evil.example")
        .body(axum::body::Body::from(
            "WEB_FORM_ID=feedback&NAME=x&EMAIL=a%40b.ru&MESSAGE=hi",
        ))
        .unwrap();
    let response = tower::ServiceExt::oneshot(bystrex_web::router(state.clone()), request)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(forms::count(&site.db, "feedback").await.unwrap(), 1);

    // Without a form code, POST is still not accepted.
    let other = post_form(&state, "/feedback/", "NAME=x").await;
    assert_eq!(other.status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_form_in_template_is_reported() {
    let site = TestSite::new().await;
    site.write(
        "pages/feedback.html",
        "---\ntitle: Form\n---\n{{ block(\"bx:form\", name=\"nope\") }}",
    );
    let state = site.state(Mode::Dev).await;
    let page = get(&state, "/feedback/").await;
    assert_eq!(page.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(page.body.contains("forms/nope.toml"), "{}", page.body);
}
