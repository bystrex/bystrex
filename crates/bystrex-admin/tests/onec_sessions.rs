#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Recorded 1C exchange sessions: recording with `[exchange_1c] record`
//! and replaying sessions from `fixtures/1c/sessions/` on a clean site.
//! The site's responses must match the recorded ones.

mod common;
mod onec;

use std::path::{Path, PathBuf};

use common::{repo, TestSite, PASSWORD};
use onec::*;
use serde_json::Value;

/// A site with the exchange that records sessions.
async fn recording_site() -> TestSite {
    let site = site().await;
    let config = site.root().join("bystrex.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(text.contains("# record = false"));
    std::fs::write(
        &config,
        text.replacen("# record = false", "record = true", 1),
    )
    .unwrap();
    site.state.reload().await.unwrap();
    site
}

fn sessions(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .map(|e| e.unwrap().path())
        .filter(|p| p.join("exchange.ndjson").is_file())
        .collect();
    dirs.sort();
    dirs
}

fn steps(dir: &Path) -> Vec<Value> {
    std::fs::read_to_string(dir.join("exchange.ndjson"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn field<'a>(step: &'a Value, name: &str) -> &'a str {
    step[name].as_str().unwrap_or_default()
}

fn mode(query: &str) -> &str {
    query
        .split('&')
        .find_map(|p| p.strip_prefix("mode="))
        .unwrap_or_default()
}

/// The `checkauth` response as the recording writes it.
fn mask_checkauth(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    if lines.first() != Some(&"success") {
        return text.to_owned();
    }
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| match i {
            2 => "{cookie}",
            _ if l.starts_with("sessid=") => "sessid={sessid}",
            _ if l.starts_with("timestamp=") => "timestamp={timestamp}",
            _ => l,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Replays a session on a clean site; returns the differences.
async fn replay(dir: &Path) -> Vec<String> {
    let site = site().await;
    let steps = steps(dir);
    let (mut cookie, mut sessid, mut timestamp) = (String::new(), String::new(), String::new());
    let mut problems = Vec::new();
    let mut i = 0;
    while i < steps.len() {
        let step = &steps[i];
        let query = field(step, "query")
            .replace("{sessid}", &sessid)
            .replace("{timestamp}", &timestamp);
        let mut headers = Vec::new();
        if step["auth"].as_bool() == Some(true) {
            headers.push(("authorization", basic("1c", PASSWORD)));
        }
        if step["cookie"].as_bool() == Some(true) {
            headers.push(("cookie", cookie.clone()));
        }
        for (key, name) in [
            ("content_type", "content-type"),
            ("user_agent", "user-agent"),
        ] {
            if let Some(value) = step[key].as_str() {
                headers.push((name, value.to_owned()));
            }
        }
        let body = step["body"]
            .as_str()
            .map(|name| std::fs::read(dir.join(name)).unwrap())
            .unwrap_or_default();
        let uri = format!("/bitrix/admin/1c_exchange.php?{query}");
        let method = field(step, "method");
        // `import` repeats while parsing runs: how many times depends on
        // the site's speed, so only the result is compared.
        let mut last = i;
        if mode(&query) == "import" {
            while last + 1 < steps.len() && steps[last + 1]["query"] == step["query"] {
                last += 1;
            }
        }
        let mut answer = call(&site, method, &uri, &headers, body.clone()).await;
        let mut tries = 0;
        while mode(&query) == "import" && answer.text.starts_with("progress") && tries < 100 {
            answer = call(&site, method, &uri, &headers, body.clone()).await;
            tries += 1;
        }
        let mut text = answer.text.clone();
        if mode(&query) == "checkauth" {
            let lines: Vec<&str> = answer.text.lines().collect();
            if lines.len() == 5 && lines[0] == "success" {
                cookie = format!("{}={}", lines[1], lines[2]);
                sessid = lines[3].trim_start_matches("sessid=").to_owned();
                timestamp = lines[4].trim_start_matches("timestamp=").to_owned();
            }
            text = mask_checkauth(&text);
        }
        let expected = &steps[last];
        let n = &expected["n"];
        if Some(u64::from(answer.status.as_u16())) != expected["status"].as_u64() {
            problems.push(format!("step {n}: status {}", answer.status));
        }
        if text != field(expected, "response") {
            problems.push(format!(
                "step {n} ({}): response {text:?}, recorded {:?}",
                field(step, "query"),
                field(expected, "response")
            ));
        }
        i = last + 1;
    }
    problems
}

#[tokio::test]
async fn recorded_sessions_replay() {
    let dirs = sessions(&repo().join("fixtures/1c/sessions"));
    if dirs.is_empty() {
        eprintln!("no recorded 1C sessions: fixtures/1c/sessions/ is empty");
    }
    for dir in dirs {
        let problems = replay(&dir).await;
        assert!(problems.is_empty(), "{}: {problems:#?}", dir.display());
    }
}

#[tokio::test]
async fn recording_replays_on_a_clean_site() {
    let site = recording_site().await;
    let exchange = Exchange::connect(&site, "1c").await;
    exchange.full(&import_xml()).await;
    // The second login is a new recording session.
    let again = Exchange::connect(&site, "1c").await;
    assert_eq!(again.get("mode=init").await, "zip=yes\nfile_limit=1048576");

    let recorded = sessions(&site.root().join("data/1c_sessions"));
    assert_eq!(recorded.len(), 2, "{recorded:?}");
    let first = steps(&recorded[0]);
    let modes: Vec<&str> = first.iter().map(|s| mode(field(s, "query"))).collect();
    assert_eq!(modes[..4], ["checkauth", "init", "file", "file"]);
    assert_eq!(*modes.last().unwrap(), "complete");
    // The body of the second file part lies next to the recording.
    let tail = std::fs::read(recorded[0].join(field(&first[3], "body"))).unwrap();
    let whole = import_xml();
    assert_eq!(tail, whole[whole.len() / 2..]);
    assert_eq!(steps(&recorded[1]).len(), 2);

    for dir in &recorded {
        let problems = replay(dir).await;
        assert!(problems.is_empty(), "{problems:#?}");
    }
}

/// Attack: the recording leaks (it is copied into a repository), so it must contain
/// no password and no session keys that could be used to log in to the exchange.
#[tokio::test]
async fn recording_keeps_no_secrets() {
    let site = recording_site().await;
    let wrong = checkauth(&site, "1c", "someone-elses-password-987").await;
    assert!(wrong.text.starts_with("failure"));
    let exchange = Exchange::connect(&site, "1c").await;
    assert_eq!(
        exchange.get("mode=init").await,
        "zip=yes\nfile_limit=1048576"
    );
    let token = exchange.cookie.trim_start_matches("BYSTREX_1C=").to_owned();

    let mut text = String::new();
    for dir in sessions(&site.root().join("data/1c_sessions")) {
        for entry in std::fs::read_dir(dir).unwrap() {
            text.push_str(&String::from_utf8_lossy(
                &std::fs::read(entry.unwrap().path()).unwrap(),
            ));
        }
    }
    assert!(text.contains("checkauth"));
    for secret in [
        PASSWORD,
        "someone-elses-password-987",
        &token,
        &exchange.sessid,
        "Basic ",
    ] {
        assert!(!text.contains(secret), "the record contains {secret:?}");
    }
    assert!(!text.contains(&basic("1c", PASSWORD)));
}

#[tokio::test]
async fn nothing_is_recorded_by_default() {
    let site = site().await;
    let exchange = Exchange::connect(&site, "1c").await;
    exchange.get("mode=init").await;
    assert!(!site.root().join("data/1c_sessions").exists());
}
