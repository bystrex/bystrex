//! The `dev`, `serve`, `check`, `import`, `reindex`, `mcp` commands.

use std::path::Path;
use std::process::ExitCode;

use anyhow::{bail, Context};
use bystrex_core::Project;
use bystrex_db::{project_import, Db};
use bystrex_web::{AppState, Mode};

pub(crate) fn require_project(root: &Path) -> anyhow::Result<()> {
    if !root.join("bystrex.toml").is_file() {
        bail!(
            "directory {} has no bystrex.toml — pass the site directory with --dir \
             or create a site: bystrex init <directory>",
            root.display()
        );
    }
    Ok(())
}

fn init_tracing(mode: Mode) {
    let default = match mode {
        Mode::Dev => "info,sqlx=warn",
        Mode::Serve => "warn,bystrex=info",
    };
    let filter = tracing_subscriber::EnvFilter::try_from_env("BYSTREX_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(default));
    // A repeated install (tests) is not an error.
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

/// Builds the server state for a site directory: opens the database, reads the project.
pub async fn app_state(root: &Path, mode: Mode) -> anyhow::Result<AppState> {
    require_project(root)?;
    let (project, _) = Project::load_lenient(root);
    let db = Db::open(&project.db_path()).await?;
    let state = AppState::new(root, db, mode)
        .await
        .with_context(|| "the project did not load; run `bystrex check` for details".to_owned())?;
    Ok(state)
}

pub async fn serve(root: &Path, bind: Option<String>, mode: Mode) -> anyhow::Result<()> {
    init_tracing(mode);
    require_project(root)?;
    // While the server runs, `bystrex restore` will not replace the database.
    let (project, _) = Project::load_lenient(root);
    let _lock = bystrex_db::backup::ServerLock::acquire(&project.db_path())?;
    drop(project);
    let state = app_state(root, mode).await?;
    let site = state.site().await;
    let https = site.project.config.https.clone();
    if https.enabled() && mode == Mode::Serve && bind.is_none() {
        drop(site);
        return crate::https::serve(root, state, https).await;
    }
    let bind = bind.unwrap_or_else(|| site.project.config.server.bind.clone());
    let listener = tokio::net::TcpListener::bind(&bind)
        .await
        .with_context(|| format!("could not bind address {bind}"))?;
    let address = listener.local_addr()?;
    match mode {
        Mode::Dev => {
            let errors = site.diagnostics.iter().filter(|d| d.is_error()).count();
            println!("Bystrex (development): http://{address}");
            if errors > 0 {
                println!("Errors in the project: {errors}. Details: bystrex check");
            }
        }
        Mode::Serve => println!("Bystrex: http://{address}"),
    }
    drop(site);

    let db = state.db().clone();
    if bystrex_db::users::count(&db).await? == 0 {
        println!("No users. To add an administrator: bystrex user add admin --admin");
    }
    let router = bystrex_admin::router(state).context("the admin did not load")?;
    // Proactive protection needs the connection address: the block list and request rate.
    crate::http::serve(listener, router, async {
        tokio::signal::ctrl_c().await.ok();
    })
    .await?;
    db.close().await;
    Ok(())
}

pub async fn check(root: &Path, json: bool) -> anyhow::Result<ExitCode> {
    let report = bystrex_web::check(root).await;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        for diagnostic in &report.diagnostics {
            println!("{diagnostic}");
        }
        if !report.diagnostics.is_empty() {
            println!();
        }
        println!(
            "{}: errors — {}, warnings — {} ({:.0} ms)",
            if report.ok {
                "Check passed"
            } else {
                "Check failed"
            },
            report.errors,
            report.warnings,
            report.elapsed_ms
        );
    }
    Ok(if report.ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

pub async fn import(root: &Path, file: &Path, json: bool) -> anyhow::Result<ExitCode> {
    require_project(root)?;
    let (project, _) = Project::load_lenient(root);
    let db = Db::open(&project.db_path()).await?;
    let outcome =
        project_import::import_file(&db, root, file, Some(crate::migrate_template::page)).await;
    // The index is derived data: a failed rebuild does not cancel the import.
    let indexed = match &outcome {
        Ok(_) => Some(bystrex_web::indexer::reindex_project(root, &db).await),
        Err(_) => None,
    };
    db.close().await;
    let outcome = outcome.with_context(|| format!("import of {} failed", file.display()))?;
    // The import may have extended the schema: agent hints follow the new schema.
    let (project, _) = Project::load_lenient(root);
    if let Err(error) = bystrex_core::codegen::write(&project) {
        eprintln!("AGENTS.md and bystrex.d.ts not updated: {error}");
    }
    let converted = crate::migrate_legacy::convert(root, &outcome.code_written);
    let report = &outcome.report;
    if !outcome.page_notes.is_empty() {
        let mut section = "## Pages\n\n".to_owned();
        for (path, notes) in &outcome.page_notes {
            for note in notes {
                let note = note.replace('`', "'");
                section.push_str(&format!("- `{}` — {note}\n", path.replace('`', "'")));
            }
        }
        crate::migrate_template::append_migration(root, &section)?;
    }
    if let Some(section) = bystrex_core::migrate_menu::checklist(&outcome.menus) {
        crate::migrate_template::append_migration(root, &section)?;
    }
    if let Some(section) = bystrex_core::migrate_site::checklist(&outcome.sites) {
        crate::migrate_template::append_migration(root, &section)?;
    }
    if let Some(section) = bystrex_core::migrate_form::checklist(&outcome.forms) {
        crate::migrate_template::append_migration(root, &section)?;
    }
    if let Some(section) = bystrex_core::migrate_mail::checklist(&outcome.report.mail_notes) {
        crate::migrate_template::append_migration(root, &section)?;
    }
    if let Some(section) = bystrex_core::migrate_group::checklist(&outcome.report.group_notes) {
        crate::migrate_template::append_migration(root, &section)?;
    }
    if !outcome.report.audit.is_empty() {
        let audit = &outcome.report.audit;
        let assigned = bystrex_core::migrate_assign::apply(root, &audit.assignments)
            .unwrap_or_else(|error| {
                eprintln!("template conditions not migrated to bystrex.toml: {error}");
                bystrex_core::migrate_assign::preview(&audit.assignments)
            });
        let section = bystrex_core::migrate_audit::checklist(audit, &assigned);
        crate::migrate_template::append_migration(root, &section)?;
    }

    if json {
        println!("{}", serde_json::to_string_pretty(report)?);
    } else {
        println!("Import: {}", file.display());
        for (kind, counts) in &report.counts {
            if *kind == "delete" {
                println!("  deleted: {}", counts.created);
                continue;
            }
            println!(
                "  {kind}: created {}, updated {}",
                counts.created, counts.updated
            );
        }
        for (path, notes) in &outcome.page_notes {
            println!("  page {path}: places not migrated — {}", notes.len());
        }
        if outcome.pages_kept > 0 {
            println!(
                "  pages already in pages/ and left as is: {}",
                outcome.pages_kept
            );
        }
        if !outcome.menus.kept.is_empty() {
            println!(
                "  menus already filled in and left as is: {}",
                outcome.menus.kept.join(", ")
            );
        }
        if !outcome.code_written.is_empty() {
            println!(
                "  old site code: {} files in {}/ (not executed)",
                outcome.code_written.len(),
                bystrex_core::migrate_code::LEGACY
            );
        }
        for line in &converted {
            println!("  {line}");
        }
        for path in &outcome.schema_files {
            println!(
                "  schema: {}",
                path.strip_prefix(root).unwrap_or(path).display()
            );
        }
        if !report.skipped.is_empty() {
            println!("Not migrated (this core version does not support such records):");
            for (kind, count) in &report.skipped {
                println!("  {kind}: {count}");
            }
        }
        if report.error_count > 0 {
            println!("Errors in records: {}", report.error_count);
            for error in &report.errors {
                println!("  {error}");
            }
        }
        match &indexed {
            Some(Ok(count)) => println!("Search index: {count} documents"),
            Some(Err(error)) => {
                println!("Search index not rebuilt: {error}. Repeat: bystrex reindex")
            }
            None => {}
        }
        println!("Next: bystrex check");
    }
    Ok(if report.error_count == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

pub async fn reindex(root: &Path) -> anyhow::Result<ExitCode> {
    require_project(root)?;
    let (project, _) = Project::load_lenient(root);
    let db = Db::open(&project.db_path()).await?;
    let result = bystrex_web::indexer::reindex_project(root, &db).await;
    db.close().await;
    let count = result.context("search index not rebuilt")?;
    println!("Search index rebuilt: {count} documents");
    Ok(ExitCode::SUCCESS)
}

/// MCP over stdio: stdout carries the protocol, the log goes to stderr.
pub async fn mcp(root: &Path) -> anyhow::Result<ExitCode> {
    require_project(root)?;
    init_tracing(Mode::Serve);
    let server = bystrex_mcp::Server::open(root)
        .await
        .context("the MCP server did not start")?;
    let input = tokio::io::BufReader::new(tokio::io::stdin());
    server.run(input, tokio::io::stdout()).await?;
    Ok(ExitCode::SUCCESS)
}

/// `bystrex backup [file]`: a database snapshot; without a file, to `data/backup/` with the date in the name.
pub async fn backup(root: &Path, file: Option<&Path>) -> anyhow::Result<ExitCode> {
    require_project(root)?;
    let (project, _) = Project::load_lenient(root);
    let db = Db::open(&project.db_path()).await?;
    let result = match file {
        Some(file) => bystrex_db::backup::snapshot(&db, file)
            .await
            .map(|size| (file.display().to_string(), size)),
        None => bystrex_db::backup::create(&db, root).await.map(|b| {
            let path = bystrex_db::backup::dir(root).join(b.name);
            (path.display().to_string(), b.size)
        }),
    };
    db.close().await;
    let (path, size) = result.context("backup not created")?;
    println!("Database backup: {path} ({size} bytes)");
    Ok(ExitCode::SUCCESS)
}

/// `bystrex restore <file>`: the database from a backup while the server is stopped. The
/// previous database is kept in `data/backup/`, and the search index is rebuilt.
pub async fn restore(root: &Path, file: &Path) -> anyhow::Result<ExitCode> {
    require_project(root)?;
    let (project, _) = Project::load_lenient(root);
    let restored = bystrex_db::backup::restore(root, &project.db_path(), file)
        .await
        .context("database not restored")?;
    if let Some(previous) = &restored.previous {
        let path = bystrex_db::backup::dir(root).join(&previous.name);
        println!("Previous database saved: {}", path.display());
    }
    println!(
        "Database restored from {} (schema version {})",
        file.display(),
        restored.version
    );
    let db = Db::open(&project.db_path()).await?;
    let result = bystrex_web::indexer::reindex_project(root, &db).await;
    db.close().await;
    let count = result.context(
        "the database is restored, but the search index is not rebuilt: bystrex reindex",
    )?;
    println!("Search index rebuilt: {count} documents");
    Ok(ExitCode::SUCCESS)
}
