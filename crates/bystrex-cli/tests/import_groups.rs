#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Migrating user groups: a `group` record gives a group with the
//! previous ID and module permissions; a taken ID is replaced with a new one and an item in
//! `MIGRATION.md`, and a repeated import recognizes the group by its previous ID. System
//! Bitrix groups map to their own. Attack: "All users" get no
//! permissions above read, no permissions are written for "Administrators", invalid
//! modules and letters are dropped, a foreign string code is not hijacked.

use std::path::Path;
use std::process::ExitCode;

use bystrex_cli::{commands, init};
use bystrex_db::groups::{self, GroupInput, GroupRow};
use serde_json::{json, Value};

async fn import(dir: &Path, records: Vec<Value>, want: ExitCode) {
    let doc = json!({"manifest": {"format": 1, "source": "test"}, "records": records});
    let file = dir.with_extension("groups.json");
    std::fs::write(&file, doc.to_string()).unwrap();
    assert_eq!(commands::import(dir, &file, false).await.unwrap(), want);
}

async fn open(dir: &Path) -> bystrex_db::Db {
    let (project, _) = bystrex_core::Project::load_lenient(dir);
    bystrex_db::Db::open(&project.db_path()).await.unwrap()
}

type Rights = Vec<(String, String)>;

async fn state(dir: &Path) -> (Vec<GroupRow>, Vec<Rights>) {
    let db = open(dir).await;
    let list = groups::list(&db).await.unwrap();
    let mut rights = Vec::new();
    for g in &list {
        rights.push(groups::module_rights(&db, g.id).await.unwrap());
    }
    db.close().await;
    (list, rights)
}

fn records() -> Vec<Value> {
    vec![
        json!({"kind": "group", "id": 1, "name": "Admins", "rights": {"main": "W"}}),
        json!({"kind": "group", "id": 2, "name": "Everyone",
               "rights": {"main": "R", "iblock": "W", "form": "D"}}),
        json!({"kind": "group", "id": 3, "code": "content", "name": "Content editors",
               "description": "News and articles", "sort": 200,
               "rights": {"main": "R", "iblock": "W", "../x": "W", "fileman": "WW"}}),
        json!({"kind": "group", "id": 5, "code": "content", "name": "Moderators", "active": false}),
        json!({"kind": "group", "id": 6, "code": "own", "name": "Foreign code"}),
        json!({"kind": "iblock", "code": "news", "id": 3, "name": "News"}),
        json!({"kind": "iblock_rights", "iblock": "news", "skipped": ["AU"],
               "rights": {"1": "X", "2": "W", "3": "R", "5": "W", "9": "R", "x": "R", "6": "<>"}}),
        json!({"kind": "iblock_rights", "iblock": "nope", "rights": {"2": "R"}}),
        // Untrusted input: no ID, no name.
        json!({"kind": "group", "id": 0, "name": "x"}),
        json!({"kind": "group", "id": 7, "name": " "}),
    ]
}

fn rights(list: &[GroupRow], all: &[Rights], id: i64) -> Rights {
    let i = list.iter().position(|g| g.id == id).unwrap();
    all[i].clone()
}

fn pair(module: &str, letter: &str) -> (String, String) {
    (module.to_owned(), letter.to_owned())
}

#[tokio::test(flavor = "multi_thread")]
async fn groups_keep_ids_and_rights() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("site");
    init::bare(&dir, "https://site.test", "Site").unwrap();
    // A group created on the new site before migration took ID 3 and the code own.
    let db = open(&dir).await;
    let own = GroupInput {
        code: Some("own".into()),
        name: "Own".into(),
        active: true,
        sort: 100,
        ..GroupInput::default()
    };
    assert_eq!(groups::save(&db, None, &own).await.unwrap(), 3);
    db.close().await;

    import(&dir, records(), ExitCode::FAILURE).await;
    let (list, all) = state(&dir).await;
    let by = |id: i64| list.iter().find(|g| g.id == id).unwrap();
    assert_eq!(by(1).name, "Administrators", "the system group is our own");
    assert!(
        rights(&list, &all, 1).is_empty(),
        "rights are not written for administrators"
    );
    assert_eq!(
        rights(&list, &all, 2),
        [pair("form", "D"), pair("main", "R")]
    );
    assert_eq!(
        (by(3).name.as_str(), by(3).code.as_deref()),
        ("Own", Some("own"))
    );
    let editors = list.iter().find(|g| g.name == "Content editors").unwrap();
    assert_ne!(editors.id, 3);
    assert_eq!(
        (
            editors.code.as_deref(),
            editors.sort,
            editors.description.as_str()
        ),
        (Some("content"), 200, "News and articles")
    );
    assert_eq!(
        rights(&list, &all, editors.id),
        [pair("iblock", "W"), pair("main", "R")]
    );
    assert_eq!((by(5).code.as_deref(), by(5).active), (None, false));
    assert_eq!(by(6).code, None, "the foreign code is not taken over");
    assert_eq!(list.len(), 6, "{list:?}");

    let checklist = std::fs::read_to_string(dir.join("MIGRATION.md")).unwrap();
    assert!(checklist.contains("## User groups"), "{checklist}");
    assert!(
        checklist.contains(&format!("ID 3 is taken, the new ID is {}", editors.id)),
        "{checklist}"
    );
    assert!(checklist.contains("`IsInGroup(3)`"), "{checklist}");
    assert!(
        checklist.contains("\"All users\": right `W` on module `iblock`"),
        "{checklist}"
    );
    assert!(
        checklist.contains("on module `../x`") && checklist.contains("`WW`"),
        "{checklist}"
    );
    assert!(
        checklist.contains("group 5: symbolic ID `content`"),
        "{checklist}"
    );

    let db = open(&dir).await;
    let mut on_news = groups::iblock_rights(&db, 3).await.unwrap();
    on_news.sort_by_key(|(group, _)| *group != 5);
    db.close().await;
    assert_eq!(
        on_news,
        [(5, "W".to_owned()), (editors.id, "R".to_owned())],
        "administrators get no record, \"All\" without W, foreign keys dropped"
    );
    for line in [
        "infoblock `news`: right `AU` not migrated",
        "right `2:W` not migrated — above read",
        "right `9:R` not migrated — the group is not migrated",
        "right `x:R` not migrated — invalid record",
        "right `6:<>` not migrated",
    ] {
        assert!(checklist.contains(line), "{line}\n{checklist}");
    }

    // Repeat: the same groups, permissions replaced rather than added.
    let mut again = records();
    again[2]["rights"] = json!({"main": "R"});
    import(&dir, again, ExitCode::FAILURE).await;
    let (list2, all2) = state(&dir).await;
    assert_eq!(list2.len(), list.len());
    assert_eq!(rights(&list2, &all2, editors.id), [pair("main", "R")]);
}
