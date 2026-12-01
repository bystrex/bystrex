#![allow(clippy::unwrap_used, clippy::expect_used)]
//! An agent gets the site schema over MCP.

use std::path::{Path, PathBuf};

use bystrex_db::{project_import, Db};
use bystrex_mcp::Server;
use serde_json::{json, Value};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Sample site with fixture data and an MCP session: messages → replies.
async fn session(dir: &Path, messages: &[Value]) -> Vec<Value> {
    copy_dir(&repo().join("crates/bystrex-cli/templates/site"), dir);
    let db = Db::memory().await.unwrap();
    project_import::import_file(&db, dir, &repo().join("fixtures/migrate.json"), None)
        .await
        .unwrap();
    let server = Server::new(dir, db).await.unwrap();
    let input: String = messages.iter().map(|m| format!("{m}\n")).collect();
    let mut output = Vec::new();
    server.run(input.as_bytes(), &mut output).await.unwrap();
    String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn call(id: u32, name: &str, arguments: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
           "params": {"name": name, "arguments": arguments}})
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_gets_schema_and_tools() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("local/php_interface")).unwrap();
    let replies = session(
        dir.path(),
        &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                   "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                              "clientInfo": {"name": "test", "version": "1"}}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            call(3, "get_schema", json!({})),
            call(4, "get_schema", json!({"iblock": "news"})),
            call(5, "render_page", json!({"path": "/news/"})),
            call(6, "list_events", json!({})),
            call(7, "check", json!({})),
            call(8, "get_schema", json!({"iblock": "nope"})),
            json!({"jsonrpc": "2.0", "id": 9, "method": "resources/list"}),
        ],
    )
    .await;
    // A notification gets no reply.
    let ids: Vec<u64> = replies.iter().map(|r| r["id"].as_u64().unwrap()).collect();
    assert_eq!(ids, [1, 2, 3, 4, 5, 6, 7, 8, 9]);
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-06-18");
    assert!(replies[0]["result"]["capabilities"]["tools"].is_object());

    let tools: Vec<&str> = replies[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        tools,
        [
            "get_schema",
            "check",
            "render_page",
            "list_events",
            "exchange_log"
        ]
    );

    let schema = &replies[2]["result"]["structuredContent"];
    let codes: Vec<&str> = schema["iblocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"news"), "{codes:?}");
    assert!(schema["pages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["url"] == "/about/"));
    let text = replies[2]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("\"news\""));

    let news = &replies[3]["result"]["structuredContent"];
    assert_eq!(news["code"], "news");
    assert!(news["id"].as_i64().is_some());
    assert!(news["properties"].is_array());

    let page = &replies[4]["result"]["structuredContent"];
    assert_eq!(page["status"], 200, "{page}");
    assert!(page["body"].as_str().unwrap().contains("<html"));

    let events = &replies[5]["result"]["structuredContent"];
    let save = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "after:element.save")
        .unwrap();
    assert_eq!(save["contour"], "async");
    assert_eq!(save["bitrix"][0], "OnAfterIBlockElementAdd");
    assert_eq!(events["queue"]["pending"], 0);

    assert_eq!(replies[6]["result"]["isError"], false);
    assert!(replies[6]["result"]["structuredContent"]["ok"].is_boolean());
    assert_eq!(replies[7]["result"]["isError"], true);
    assert_eq!(replies[8]["error"]["code"], -32601);
}

/// 1C exchange log: without the "Catalog" module it is an error, with it there are sessions and steps.
#[tokio::test(flavor = "multi_thread")]
async fn agent_reads_exchange_log() {
    use bystrex_db::catalog::{self, exchange_log};
    let dir = tempfile::tempdir().unwrap();
    copy_dir(
        &repo().join("crates/bystrex-cli/templates/site"),
        dir.path(),
    );
    let run = |dir: PathBuf, db: Db| async move {
        let server = Server::new(&dir, db).await.unwrap();
        let input: String = [
            call(1, "exchange_log", json!({})),
            call(2, "exchange_log", json!({"session": "abc"})),
            call(3, "exchange_log", json!({"session": ""})),
        ]
        .iter()
        .map(|m| format!("{m}\n"))
        .collect();
        let mut output = Vec::new();
        server.run(input.as_bytes(), &mut output).await.unwrap();
        String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .collect::<Vec<_>>()
    };
    let off = run(dir.path().to_owned(), Db::memory().await.unwrap()).await;
    assert_eq!(off[0]["result"]["isError"], true);

    let config = dir.path().join("bystrex.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        &config,
        text.replacen("catalog = false", "catalog = true", 1),
    )
    .unwrap();
    let db = Db::memory().await.unwrap();
    catalog::ensure(&db).await.unwrap();
    let step = |session, mode, status, message| exchange_log::Step {
        session,
        mode,
        status,
        message,
        ..exchange_log::Step::default()
    };
    for s in [
        step(None, "checkauth", "failure", "Authorization failed."),
        step(Some("abc"), "checkauth", "success", ""),
        step(Some("abc"), "import", "progress", "Step 1"),
        step(Some("abc"), "import", "progress", "Step 2"),
        step(Some("abc"), "import", "failure", "File not parsed"),
    ] {
        exchange_log::push(&db, &s).await.unwrap();
    }
    let on = run(dir.path().to_owned(), db).await;
    let sessions = on[0]["result"]["structuredContent"]["sessions"]
        .as_array()
        .unwrap();
    assert_eq!(sessions.len(), 2, "{sessions:?}");
    assert_eq!(sessions[0]["session"], "abc");
    assert_eq!(sessions[0]["steps"], 3, "progress repeats are merged");
    assert_eq!(sessions[0]["failures"], 1);
    assert_eq!(sessions[0]["last_message"], "File not parsed");
    let steps = on[1]["result"]["structuredContent"]["steps"]
        .as_array()
        .unwrap();
    assert_eq!(steps[1]["repeats"], 2);
    assert_eq!(steps[1]["message"], "Step 2");
    let anonymous = on[2]["result"]["structuredContent"]["steps"]
        .as_array()
        .unwrap();
    assert_eq!(anonymous.len(), 1);
    assert_eq!(anonymous[0]["mode"], "checkauth");
}
