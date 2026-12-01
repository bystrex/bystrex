#![allow(clippy::unwrap_used, clippy::expect_used)]
//! REST API: access only to infoblocks with REST enabled, the permissions of the key
//! owner's groups, reading with a filter and pages, writing with events, web forms.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use bystrex_db::users::{self, Membership, UserInput};
use bystrex_db::{api_keys, event_log, forms, groups, iblocks};
use bystrex_web::{router, AppState, Mode};
use common::TestSite;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

async fn call(
    state: &AppState,
    method: &str,
    path: &str,
    key: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(path);
    if let Some(key) = key {
        request = request.header("authorization", format!("Bearer {key}"));
    }
    let body = match body {
        Some(v) => {
            request = request.header("content-type", "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let response = router(state.clone())
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into()));
    (status, value)
}

async fn get(state: &AppState, path: &str, key: Option<&str>) -> (StatusCode, Value) {
    call(state, "GET", path, key, None).await
}

async fn user_with_key(site: &TestSite, login: &str, groups: &[i64]) -> (i64, String) {
    let input = UserInput {
        login: login.into(),
        email: format!("{login}@example.com"),
        active: true,
        ..UserInput::default()
    };
    let id = users::save(&site.db, None, &input, None).await.unwrap();
    let list: Vec<Membership> = groups
        .iter()
        .map(|g| Membership {
            group_id: *g,
            active_from: None,
            active_to: None,
        })
        .collect();
    users::set_memberships(&site.db, id, &list).await.unwrap();
    let (_, key) = api_keys::issue(&site.db, id, "test").await.unwrap();
    (id, key)
}

fn codes(rows: &Value) -> Vec<String> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|r| r["CODE"].as_str().unwrap().to_owned())
        .collect()
}

const LIST: &str = "/api/iblocks/news/elements";

#[tokio::test(flavor = "multi_thread")]
async fn iblock_elements_through_rest() {
    let site = TestSite::new().await;
    // Without the infoblock's "REST access" flag it is not in the API.
    let state = site.state(Mode::Serve).await;
    let (status, body) = get(&state, LIST, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(get(&state, "/api/iblocks", None).await.1, json!([]));
    let (status, body) = get(&state, "/api/nothing", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body["error"].is_string());

    let schema = site.root().join("schema/news.toml");
    let text = std::fs::read_to_string(&schema).unwrap();
    std::fs::write(
        &schema,
        text.replace("kind = \"content\"", "kind = \"content\"\nrest = true"),
    )
    .unwrap();
    let state = site.state(Mode::Serve).await;
    // The flag is set, but "All users" have no permission on the infoblock.
    let (status, body) = get(&state, LIST, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");

    let news = iblocks::by_code(&site.db, "news")
        .await
        .unwrap()
        .unwrap()
        .id;
    let editors = groups::save(
        &site.db,
        None,
        &groups::GroupInput {
            name: "API editors".into(),
            active: true,
            sort: 100,
            ..groups::GroupInput::default()
        },
    )
    .await
    .unwrap();
    groups::set_iblock_rights(
        &site.db,
        news,
        &[(groups::EVERYONE, "R".into()), (editors, "W".into())],
    )
    .await
    .unwrap();

    // Reading without a key: only active elements, filter, pages.
    let (status, body) = get(&state, LIST, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut all = codes(&body["rows"]);
    all.sort();
    assert_eq!(
        all,
        ["new-office-opening", "new-standard", "year-in-review"]
    );
    let (_, page) = get(&state, &format!("{LIST}?limit=1&page=2"), None).await;
    assert_eq!(page["rows"].as_array().unwrap().len(), 1);
    assert!(page["nav"].is_object(), "{page}");
    let filter = "filter=%7B%22CODE%22%3A%22year-in-review%22%7D&select=ID,CODE,NAME";
    let (_, one) = get(&state, &format!("{LIST}?{filter}"), None).await;
    assert_eq!(codes(&one["rows"]), ["year-in-review"]);
    assert_eq!(one["rows"][0]["NAME"], "Year in review");
    let (status, _) = get(&state, &format!("{LIST}?select=PROPERTY_X.NAME"), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = get(&state, &format!("{LIST}/110"), None).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a reader does not see an inactive element"
    );
    let (status, one) = get(&state, &format!("{LIST}/102"), None).await;
    assert_eq!(
        (status, &one["CODE"]),
        (StatusCode::OK, &json!("new-office-opening"))
    );
    let (_, list) = get(&state, "/api/iblocks", None).await;
    assert_eq!(list[0]["CODE"], "news");
    assert_eq!(list[0]["RIGHT"], "R");
    let (_, tree) = get(&state, "/api/iblocks/news/sections", None).await;
    let levels: Vec<(String, i64)> = tree
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["CODE"].as_str().unwrap().into(),
                s["DEPTH_LEVEL"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        levels,
        [
            ("company".into(), 1),
            ("2026".into(), 2),
            ("industry".into(), 1)
        ]
    );

    // Writing: an editor key; a reader gets 403, no key gives 401.
    let (editor, key) = user_with_key(&site, "editor", &[editors]).await;
    let (_, reader_key) = user_with_key(&site, "reader", &[]).await;
    let item = json!({ "NAME": "News from the API", "CODE": "iz-api", "PROPERTY_VALUES": { "SOURCE": "API" } });
    let (status, _) = call(&state, "POST", LIST, Some(&reader_key), Some(item.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(&state, "POST", LIST, None, Some(item.clone())).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = get(&state, LIST, Some("bx_0000")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, made) = call(&state, "POST", LIST, Some(&key), Some(item)).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let id = made["ID"].as_i64().unwrap();
    let (_, shown) = get(&state, &format!("{LIST}/{id}"), None).await;
    assert_eq!(shown["NAME"], "News from the API");
    let (status, bad) = call(
        &state,
        "POST",
        LIST,
        Some(&key),
        Some(json!({ "CODE": "x" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    assert!(!bad["errors"].as_array().unwrap().is_empty());

    let path = format!("{LIST}/{id}");
    let (status, _) = call(
        &state,
        "PATCH",
        &path,
        Some(&key),
        Some(json!({ "NAME": "Fixed" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(get(&state, &path, None).await.1["NAME"], "Fixed");
    // The editor sees inactive ones too; a foreign infoblock at the news address gives 404.
    assert_eq!(
        get(&state, &format!("{LIST}/110"), Some(&key)).await.0,
        StatusCode::OK
    );
    let (status, _) = call(&state, "DELETE", &format!("{LIST}/204"), Some(&key), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = call(&state, "DELETE", &path, Some(&key), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        get(&state, &path, Some(&key)).await.0,
        StatusCode::NOT_FOUND
    );
    let log = event_log::recent_in(&site.db, Some("iblock"), 10)
        .await
        .unwrap();
    let actions: Vec<&str> = log.iter().map(|e| e.action.as_str()).collect();
    for action in ["element.add", "element.update", "element.delete"] {
        assert!(actions.contains(&action), "{actions:?}");
    }
    assert!(log.iter().all(|e| e.user_id == Some(editor)));

    // A revoked key does not work.
    let keys = api_keys::list(&site.db, Some(editor)).await.unwrap();
    api_keys::set_active(&site.db, keys[0].id, false)
        .await
        .unwrap();
    assert_eq!(
        get(&state, LIST, Some(&key)).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(keys[0].prefix, key[..10]);
}

#[tokio::test(flavor = "multi_thread")]
async fn web_form_through_rest() {
    let site = TestSite::new().await;
    let state = site.state(Mode::Serve).await;
    let (status, form) = get(&state, "/api/forms/feedback", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(form["fields"][1]["code"], "EMAIL");
    assert_eq!(
        get(&state, "/api/forms/nope", None).await.0,
        StatusCode::NOT_FOUND
    );

    let (status, body) = call(
        &state,
        "POST",
        "/api/forms/feedback",
        None,
        Some(json!({ "NAME": "John" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body["errors"].to_string().contains("E-mail"), "{body}");
    let (status, body) = call(
        &state,
        "POST",
        "/api/forms/feedback",
        None,
        Some(json!("text")),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let full = json!({ "NAME": "John", "EMAIL": "ivan@example.com", "MESSAGE": "Call back" });
    let (status, body) = call(&state, "POST", "/api/forms/feedback", None, Some(full)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(body["result_id"].as_i64().is_some());
    assert_eq!(forms::count(&site.db, "feedback").await.unwrap(), 1);
}
