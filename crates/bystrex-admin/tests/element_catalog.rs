#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The "Trade catalog" tab of a catalog element: weight and sides are saved,
//! a wrong value is refused without saving the element.

mod common;

use axum::http::StatusCode;
use bystrex_core::migrate::Reader;
use bystrex_db::import::{self, Options};
use bystrex_db::sale::delivery;
use common::{repo, TestSite};

#[tokio::test]
async fn catalog_tab_saves_weight_and_sides() {
    let site = TestSite::new().await;
    let config = site.root().join("bystrex.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        &config,
        text.replacen("catalog = false", "catalog = true", 1),
    )
    .unwrap();
    site.state.reload().await.unwrap();
    let opts = Options {
        catalog: true,
        exchange_codes: false,
    };
    let reader = Reader::open(&repo().join("fixtures/catalog.json")).unwrap();
    import::run_with(&site.db, reader, opts).await.unwrap();
    let (drill, iblock): (i64, i64) =
        sqlx::query_as("SELECT id, iblock_id FROM elements WHERE xml_id = 't-drill'")
            .fetch_one(site.db.read())
            .await
            .unwrap();
    site.user("admin", &[1]).await;
    let mut admin = site.login("admin").await;
    let edit =
        format!("/bitrix/admin/iblock_element_edit.php?IBLOCK_ID={iblock}&ID={drill}&lang=ru");

    let page = admin.get(&edit).await;
    assert!(
        page.body.contains("Trade catalog") && page.body.contains("CAT_WEIGHT"),
        "{}",
        page.body
    );

    let bad = admin
        .submit(&edit, "NAME=Changed&CAT_WEIGHT=-5&CAT_LENGTH=abc")
        .await;
    assert_eq!(bad.status, StatusCode::OK);
    assert!(
        bad.body.contains("Weight, g:") && bad.body.contains("Length, mm:"),
        "{}",
        bad.body
    );
    let name: String = sqlx::query_scalar("SELECT name FROM elements WHERE id = ?1")
        .bind(drill)
        .fetch_one(site.db.read())
        .await
        .unwrap();
    assert_ne!(name, "Changed", "a refused tab saves nothing");

    admin.get(&edit).await;
    let ok = admin
        .submit(
            &edit,
            "NAME=Drill&ACTIVE=Y&CAT_WEIGHT=1500&CAT_LENGTH=300&CAT_WIDTH=&CAT_HEIGHT=120",
        )
        .await;
    assert_eq!(ok.status, StatusCode::SEE_OTHER, "{}", ok.body);
    let s = delivery::sizes(&site.db, drill).await.unwrap();
    assert_eq!(
        (s.weight, s.length, s.width, s.height),
        (Some(1500), Some(300), None, Some(120))
    );
}
