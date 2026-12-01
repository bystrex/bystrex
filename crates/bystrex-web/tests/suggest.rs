#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Search suggestion: `?ajax_call=y` on the search page, GET and form POST.

mod common;

use axum::http::StatusCode;
use bystrex_web::Mode;
use common::{get, post_form, TestSite};

#[tokio::test(flavor = "multi_thread")]
async fn suggests_titles_while_typing() {
    let site = TestSite::with_vacancies().await;
    let state = site.state(Mode::Serve).await;

    // «мен» is the start of the word «Менеджер»; «Аккаунт-менеджер» is one word and does not match.
    let reply = get(&state, "/search/?ajax_call=y&q=мен").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        reply.body.contains("<b>Мен</b>еджер по продажам"),
        "{}",
        reply.body
    );
    assert!(!reply.body.contains("Аккаунт"), "{}", reply.body);
    assert!(!reply.body.contains("<html"), "{}", reply.body);
    assert!(
        reply.body.contains("/search/?q=%D0%BC%D0%B5%D0%BD"),
        "{}",
        reply.body
    );
    // An inactive vacancy is not suggested.
    let reply = get(&state, "/search/?ajax_call=y&q=арх").await;
    assert!(!reply.body.contains("Архивная"), "{}", reply.body);

    // This is how the Bitrix suggestion sends its request: a form POST to the search page.
    let reply = post_form(
        &state,
        "/search/",
        "ajax_call=y&INPUT_ID=title-search-input&q=%D1%80%D1%83%D0%BA",
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains("<b>Рук</b>оводитель"), "{}", reply.body);
    let reply = post_form(&state, "/vacancies/", "q=x").await;
    assert_eq!(reply.status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test(flavor = "multi_thread")]
async fn builtin_template_when_theme_has_none() {
    let site = TestSite::with_vacancies().await;
    std::fs::remove_file(site.root().join("local/templates/main/search.title.html")).unwrap();
    let state = site.state(Mode::Serve).await;
    let reply = get(&state, "/search/?ajax_call=y&q=тест").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        reply.body.contains("class=\"bx-suggest\""),
        "{}",
        reply.body
    );
    assert!(reply.body.contains("<b>Тест</b>ировщик"), "{}", reply.body);
}
