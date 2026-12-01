//! Checks that need the database: schema drift and redirects.

use std::collections::{HashMap, HashSet};

use bystrex_core::Diagnostic;
use bystrex_db::paths::RedirectRow;
use bystrex_db::schema_plan::{self, Action};
use bystrex_db::{elements, iblocks, paths, sections, Db, DbError};

use crate::site::Site;

const DB_FILE: &str = "data/bystrex.db";

pub(super) async fn check(site: &Site, diagnostics: &mut Vec<Diagnostic>) {
    let path = site.project.db_path();
    if !path.exists() {
        return;
    }
    let result = async {
        let db = Db::open_read_only(&path).await?;
        let outcome = check_db(site, &db, diagnostics).await;
        db.close().await;
        outcome
    }
    .await;
    if let Err(error) = result {
        diagnostics.push(
            Diagnostic::warning(
                "BX600",
                DB_FILE,
                format!("could not check the database: {error}"),
            )
            .with_hint("run `bystrex dev` — it applies the core migrations"),
        );
    }
}

async fn check_db(site: &Site, db: &Db, diagnostics: &mut Vec<Diagnostic>) -> Result<(), DbError> {
    let project = &site.project;
    let rows = iblocks::list(db).await?;
    for row in &rows {
        if project.iblock(&row.code).is_none() {
            diagnostics.push(
                Diagnostic::error(
                    "BX601",
                    DB_FILE,
                    format!(
                        "infoblock \"{}\" is in the database but not described in schema/",
                        row.code
                    ),
                )
                .with_hint(format!(
                    "restore the schema/{}.toml file: the data stays in the database and is not deleted by itself; \
                     to delete the infoblock with its data: bystrex schema apply --allow-destructive",
                    row.code
                )),
            );
        }
    }
    for iblock in &project.iblocks {
        if !rows.iter().any(|r| r.code == iblock.code()) {
            diagnostics.push(
                Diagnostic::warning(
                    "BX603",
                    iblock.file.clone(),
                    format!(
                        "infoblock \"{}\" is not created in the database yet",
                        iblock.code()
                    ),
                )
                .with_hint("it is created when `bystrex dev` or `bystrex serve` starts"),
            );
        }
    }
    for change in schema_plan::plan(db, &project.iblocks).await? {
        if !change.destructive || change.action == Action::RemoveIblock {
            continue;
        }
        let file = project
            .iblock(&change.iblock)
            .map_or_else(|| DB_FILE.to_owned(), |i| i.file.clone());
        let property = change.property.as_deref().unwrap_or_default();
        let what = match change.action {
            Action::RemoveProperty => "the property was removed from the schema".to_owned(),
            _ => format!("changed ({})", change.fields.join(", ")),
        };
        diagnostics.push(
            Diagnostic::warning(
                "BX602",
                file,
                format!(
                    "{}.{property}: {what}, but elements in the database ({}) have values \
                     that would be lost; the change is not applied",
                    change.iblock, change.lost
                ),
            )
            .with_hint(
                "view: bystrex schema plan; apply: bystrex schema apply --allow-destructive",
            ),
        );
    }
    check_redirects(site, db, diagnostics).await
}

/// Where a rule leads for a path: the same logic as the server, but in memory.
fn follow<'a>(
    rules: &'a [RedirectRow],
    exact: &HashMap<&str, &'a RedirectRow>,
    path: &str,
) -> Option<String> {
    if let Some(rule) = exact.get(path) {
        return Some(rule.to_path.clone());
    }
    rules
        .iter()
        .filter(|r| r.is_prefix && path.starts_with(&r.from_path))
        .max_by_key(|r| r.from_path.len())
        .map(|r| format!("{}{}", r.to_path, &path[r.from_path.len()..]))
}

async fn check_redirects(
    site: &Site,
    db: &Db,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), DbError> {
    let rules = paths::all_redirects(db).await?;
    let exact: HashMap<&str, &RedirectRow> = rules
        .iter()
        .filter(|r| !r.is_prefix)
        .map(|r| (r.from_path.as_str(), r))
        .collect();

    for rule in &rules {
        let shown = if rule.is_prefix {
            format!("{}*", rule.from_path)
        } else {
            rule.from_path.clone()
        };
        // A loop: the rule chain returns to an already visited address.
        let mut seen = HashSet::from([rule.from_path.clone()]);
        let mut cursor = rule.to_path.clone();
        for _ in 0..32 {
            if !seen.insert(cursor.clone()) {
                diagnostics.push(Diagnostic::error(
                    "BX701",
                    DB_FILE,
                    format!("redirect {shown} → {} forms a loop", rule.to_path),
                ));
                break;
            }
            match follow(&rules, &exact, &cursor) {
                Some(next) => cursor = next,
                None => break,
            }
        }
        // A conflict: the rule comes before the page and makes it unreachable.
        if rule.is_prefix {
            continue;
        }
        let from = rule.from_path.as_str();
        let occupied = site.page_urls.contains_key(from)
            || site.page_legacy.contains_key(from)
            || site.list_urls.contains_key(from)
            || paths::resolve_legacy(db, from).await?.is_some()
            || elements::by_url(db, from).await?.is_some()
            || sections::by_url(db, from).await?.is_some();
        if occupied {
            diagnostics.push(
                Diagnostic::error(
                    "BX702",
                    DB_FILE,
                    format!(
                        "redirect {from} → {} overrides an existing page",
                        rule.to_path
                    ),
                )
                .with_hint("redirects are checked before pages: remove the rule or the page"),
            );
        }
    }
    Ok(())
}
