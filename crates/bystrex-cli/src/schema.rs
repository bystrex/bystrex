//! `bystrex schema plan` and `bystrex schema apply`.

use std::path::Path;
use std::process::ExitCode;

use anyhow::Context;
use bystrex_core::Project;
use bystrex_db::schema_plan::{self, Action, SchemaChange};
use bystrex_db::Db;

use crate::commands::require_project;

pub enum Run {
    Plan,
    Apply { allow_destructive: bool },
}

pub async fn run(root: &Path, run: Run, json: bool) -> anyhow::Result<ExitCode> {
    require_project(root)?;
    // Strict loading only: a schema with an error would look like a deleted infoblock.
    let project = Project::load(root)
        .context("the schema did not load — fix the errors shown by `bystrex check`")?;
    let db = Db::open(&project.db_path()).await?;
    let result = async {
        let plan = schema_plan::plan(&db, &project.iblocks).await?;
        let pending = match run {
            Run::Plan => None,
            Run::Apply { allow_destructive } => Some(
                schema_plan::apply(
                    &db,
                    &project.iblocks,
                    &project.config.site_dirs(),
                    allow_destructive,
                )
                .await?,
            ),
        };
        anyhow::Ok((plan, pending))
    }
    .await;
    let reindexed = match &result {
        Ok((plan, Some(_))) if !plan.is_empty() => {
            Some(bystrex_web::indexer::reindex_project(root, &db).await)
        }
        _ => None,
    };
    db.close().await;
    let (plan, pending) = result?;

    if json {
        let report = serde_json::json!({ "plan": plan, "pending": pending });
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print_plan(&plan, pending.is_some());
        if let Some(pending) = &pending {
            if pending.is_empty() {
                println!("Schema applied.");
            } else {
                println!(
                    "Changes with data loss not applied: {}. \
                     To apply: bystrex schema apply --allow-destructive",
                    pending.len()
                );
            }
        }
        if let Some(Err(error)) = &reindexed {
            println!("Search index not rebuilt: {error}. Repeat: bystrex reindex");
        }
    }
    Ok(match pending {
        Some(pending) if !pending.is_empty() => ExitCode::FAILURE,
        _ => ExitCode::SUCCESS,
    })
}

fn print_plan(plan: &[SchemaChange], applying: bool) {
    if plan.is_empty() {
        println!("The database schema matches the files.");
        return;
    }
    println!(
        "{}",
        if applying {
            "Schema changes:"
        } else {
            "Schema migration plan:"
        }
    );
    for change in plan {
        let target = match &change.property {
            Some(p) => format!("{}.{p}", change.iblock),
            None => format!("infoblock {}", change.iblock),
        };
        let (mark, what) = match change.action {
            Action::AddIblock => ("+", "new".to_owned()),
            Action::AddProperty => ("+", "new property".to_owned()),
            Action::ChangeIblock | Action::ChangeProperty => {
                ("~", format!("changed: {}", change.fields.join(", ")))
            }
            Action::RemoveIblock => ("-", format!("being deleted (elements: {})", change.lost)),
            Action::RemoveProperty => ("-", "property being deleted".to_owned()),
        };
        let loss = if change.lost > 0 && change.action != Action::RemoveIblock {
            format!("; values will be lost in elements: {}", change.lost)
        } else {
            String::new()
        };
        let flag = if change.destructive {
            "  [--allow-destructive required]"
        } else {
            ""
        };
        println!("  {mark} {target} — {what}{loss}{flag}");
    }
}
