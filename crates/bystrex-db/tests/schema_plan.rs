#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Schema migrations: additive changes apply on their own, destructive ones only with confirmation.

use bystrex_core::schema::IblockSchema;
use bystrex_core::schema_file::SchemaFile;
use bystrex_core::sites::SiteDirs;
use bystrex_db::schema_plan::{self, Action, SchemaChange};
use bystrex_db::{iblocks, Db};
use serde_json::{json, Value};

fn schema(code: &str, props: &str) -> IblockSchema {
    let text = format!("[iblock]\ncode = \"{code}\"\nname = \"Products\"\n{props}");
    let file = SchemaFile::parse(&text).unwrap();
    IblockSchema {
        header: file.iblock.unwrap(),
        properties: file.properties,
        landings: Vec::new(),
        file: format!("schema/{code}.toml"),
    }
}

const V1: &str = r#"
[[property]]
code = "PRICE"
name = "Price"
type = "string"
[[property]]
code = "QTY"
name = "Stock"
type = "string"
[[property]]
code = "COLOR"
name = "Color"
type = "enum"
values = ["red", "green"]
[[property]]
code = "TAGS"
name = "Labels"
type = "string"
multiple = true
[[property]]
code = "OLD"
name = "Old"
type = "string"
"#;

const V2: &str = r#"
[[property]]
code = "PRICE"
name = "Price"
type = "number"
filterable = true
[[property]]
code = "QTY"
name = "Stock"
type = "number"
[[property]]
code = "COLOR"
name = "Color"
type = "enum"
values = ["red"]
[[property]]
code = "TAGS"
name = "Labels"
type = "string"
[[property]]
code = "NEW"
name = "New"
type = "string"
"#;

async fn element(db: &Db, iblock: i64, code: &str, props: Value) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO elements (iblock_id, code, name, props) VALUES (?1, ?2, ?2, ?3) RETURNING id",
    )
    .bind(iblock)
    .bind(code)
    .bind(props.to_string())
    .fetch_one(db.write())
    .await
    .unwrap()
}

async fn props(db: &Db, id: i64) -> Value {
    let text: String = sqlx::query_scalar("SELECT props FROM elements WHERE id = ?1")
        .bind(id)
        .fetch_one(db.read())
        .await
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

fn brief(changes: &[SchemaChange]) -> Vec<(String, Action, i64, bool)> {
    changes
        .iter()
        .map(|c| {
            (
                c.property.clone().unwrap_or_default(),
                c.action,
                c.lost,
                c.destructive,
            )
        })
        .collect()
}

#[tokio::test]
async fn destructive_changes_wait_for_confirmation() {
    let db = Db::memory().await.unwrap();
    iblocks::sync(&db, &[schema("goods", V1)], &SiteDirs::default(), &[])
        .await
        .unwrap();
    let id = iblocks::by_code(&db, "goods").await.unwrap().unwrap().id;
    let first = json!({"PRICE": "100", "QTY": "5", "COLOR": "red", "TAGS": ["a", "b"], "OLD": "x"});
    let second = json!({"PRICE": "expensive", "QTY": "7", "COLOR": "green", "OLD": "y"});
    let e1 = element(&db, id, "e1", first.clone()).await;
    let e2 = element(&db, id, "e2", second.clone()).await;

    let v2 = [schema("goods", V2)];
    let plan = schema_plan::plan(&db, &v2).await.unwrap();
    assert_eq!(
        brief(&plan),
        [
            ("PRICE".into(), Action::ChangeProperty, 1, true),
            ("QTY".into(), Action::ChangeProperty, 0, false),
            ("COLOR".into(), Action::ChangeProperty, 1, true),
            ("TAGS".into(), Action::ChangeProperty, 1, true),
            ("NEW".into(), Action::AddProperty, 0, false),
            ("OLD".into(), Action::RemoveProperty, 2, true),
        ]
    );
    assert_eq!(plan[0].fields, ["type"]);

    // The server applies only what does not lose data: "5" became a number.
    iblocks::sync(&db, &v2, &SiteDirs::default(), &[])
        .await
        .unwrap();
    assert_eq!(props(&db, e1).await["QTY"], json!(5));
    assert_eq!(props(&db, e1).await["PRICE"], "100");
    assert_eq!(props(&db, e2).await["OLD"], "y");
    let pending = schema_plan::plan(&db, &v2).await.unwrap();
    let destructive: Vec<_> = brief(&pending).into_iter().filter(|c| c.3).collect();
    assert_eq!(destructive.len(), 4, "{pending:#?}");

    let left = schema_plan::apply(&db, &v2, &SiteDirs::default(), true)
        .await
        .unwrap();
    assert!(left.is_empty(), "{left:#?}");
    assert_eq!(
        props(&db, e1).await,
        json!({"PRICE": 100, "QTY": 5, "COLOR": "red"})
    );
    assert_eq!(props(&db, e2).await, json!({"QTY": 7}));
    assert!(schema_plan::plan(&db, &v2).await.unwrap().is_empty());
}

#[tokio::test]
async fn extra_iblocks_are_removed_by_apply() {
    let db = Db::memory().await.unwrap();
    let all = [schema("goods", V1), schema("empty", "")];
    iblocks::sync(&db, &all, &SiteDirs::default(), &[])
        .await
        .unwrap();
    let goods = iblocks::by_code(&db, "goods").await.unwrap().unwrap().id;
    element(&db, goods, "e1", json!({})).await;

    let none: [IblockSchema; 0] = [];
    let plan = schema_plan::plan(&db, &none).await.unwrap();
    let removals: Vec<_> = plan
        .iter()
        .map(|c| (c.iblock.as_str(), c.action, c.destructive))
        .collect();
    assert_eq!(
        removals,
        [
            ("empty", Action::RemoveIblock, false),
            ("goods", Action::RemoveIblock, true)
        ]
    );
    let left = schema_plan::apply(&db, &none, &SiteDirs::default(), false)
        .await
        .unwrap();
    assert_eq!(left.len(), 1);
    assert!(iblocks::by_code(&db, "empty").await.unwrap().is_none());
    assert!(iblocks::by_code(&db, "goods").await.unwrap().is_some());
    assert!(schema_plan::apply(&db, &none, &SiteDirs::default(), true)
        .await
        .unwrap()
        .is_empty());
    assert!(iblocks::list(&db).await.unwrap().is_empty());
}
