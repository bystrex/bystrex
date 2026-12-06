//! Bystrex command line: `init`, `dev`, `serve`, `check`, `import`, `reindex`, `schema`, `user`, `module`, `migrate` (`verify`, `sync`, `template`, `plugin`), `mcp`.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context;
use clap::{Parser, Subcommand};

pub use args::{MigrateAction, MigrateArgs, ModuleAction, SchemaAction, UserAction};

mod args;
pub mod commands;
pub mod http;
pub mod https;
pub mod init;
pub mod migrate;
pub mod migrate_component;
pub mod migrate_fetch;
mod migrate_files;
pub mod migrate_legacy;
pub mod migrate_old;
pub mod migrate_plugin;
pub mod migrate_run;
pub mod migrate_site_template;
pub mod migrate_sync;
pub mod migrate_template;
pub mod module;
mod module_new;
pub mod schema;
pub mod user;

#[derive(Debug, Parser)]
#[command(
    name = "bystrex",
    version,
    about = "Bystrex — a CMS in Rust, compatible with 1C-Bitrix"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Create the sample site in a new directory
    Init {
        /// Site directory (created; must be empty)
        dir: PathBuf,
        /// Site template
        #[arg(long, default_value = "site")]
        template: String,
    },
    /// Run the development server: files are reloaded on the fly, errors are detailed
    Dev {
        #[command(flatten)]
        project: ProjectArgs,
        /// Address and port; server.bind from bystrex.toml by default
        #[arg(long)]
        bind: Option<String>,
    },
    /// Run the production server
    Serve {
        #[command(flatten)]
        project: ProjectArgs,
        /// Address and port; server.bind from bystrex.toml by default
        #[arg(long)]
        bind: Option<String>,
    },
    /// Check the config, schema, templates and redirects without starting the server
    Check {
        #[command(flatten)]
        project: ProjectArgs,
        /// JSON output, for AI agents and CI
        #[arg(long)]
        json: bool,
    },
    /// Migrate from Bitrix in one command: bystrex migrate https://old.example --token …;
    /// verify checks previous addresses, template and plugin translate templates and site PHP
    Migrate(MigrateArgs),
    /// Import data from an open-format file (.json or .ndjson)
    Import {
        /// Import file
        file: PathBuf,
        #[command(flatten)]
        project: ProjectArgs,
        /// JSON report
        #[arg(long)]
        json: bool,
    },
    /// Rebuild the search index (search and smart filter) from the database
    Reindex {
        #[command(flatten)]
        project: ProjectArgs,
    },
    /// Database backup: a consistent snapshot of a running server
    Backup {
        /// Backup file; data/backup/bystrex-<date>.db by default
        file: Option<PathBuf>,
        #[command(flatten)]
        project: ProjectArgs,
    },
    /// Restore the database from a backup. The server must be stopped; the previous
    /// database is kept in data/backup/
    Restore {
        /// Backup file made by `bystrex backup`
        file: PathBuf,
        #[command(flatten)]
        project: ProjectArgs,
    },
    /// Infoblock schema migrations: what will change in the database after editing schema/
    Schema {
        #[command(subcommand)]
        action: SchemaAction,
    },
    /// Control panel users: add, change password
    User {
        #[command(subcommand)]
        action: UserAction,
    },
    /// Third-party modules in local/modules/: install, update, remove
    Module {
        #[command(subcommand)]
        action: ModuleAction,
    },
    /// MCP server for an AI agent over stdio: schema, checks, events, page rendering
    Mcp {
        #[command(flatten)]
        project: ProjectArgs,
    },
}

#[derive(Debug, clap::Args)]
pub struct ProjectArgs {
    /// Site directory (where bystrex.toml is)
    #[arg(long, default_value = ".")]
    pub dir: PathBuf,
}

/// Runs a command. Exit code 1 means the check or import found errors.
pub fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        match cli.command {
            Command::Init { dir, template } => {
                init::run(&dir, &template).await?;
                Ok(ExitCode::SUCCESS)
            }
            Command::Dev { project, bind } => {
                commands::serve(&project.dir, bind, bystrex_web::Mode::Dev).await?;
                Ok(ExitCode::SUCCESS)
            }
            Command::Serve { project, bind } => {
                commands::serve(&project.dir, bind, bystrex_web::Mode::Serve).await?;
                Ok(ExitCode::SUCCESS)
            }
            Command::Check { project, json } => commands::check(&project.dir, json).await,
            Command::Import {
                file,
                project,
                json,
            } => commands::import(&project.dir, &file, json).await,
            Command::Reindex { project } => commands::reindex(&project.dir).await,
            Command::Backup { file, project } => {
                commands::backup(&project.dir, file.as_deref()).await
            }
            Command::Restore { file, project } => commands::restore(&project.dir, &file).await,
            Command::Schema { action } => match action {
                SchemaAction::Plan { project, json } => {
                    schema::run(&project.dir, schema::Run::Plan, json).await
                }
                SchemaAction::Apply {
                    project,
                    allow_destructive,
                    json,
                } => {
                    schema::run(&project.dir, schema::Run::Apply { allow_destructive }, json).await
                }
            },
            Command::User { action } => match action {
                UserAction::Add {
                    login,
                    email,
                    admin,
                    project,
                } => user::add(&project.dir, &login, &email, admin).await,
                UserAction::Passwd { login, project } => user::passwd(&project.dir, &login).await,
            },
            Command::Module { action } => match action {
                ModuleAction::Add { source, project } => {
                    module::add(&project.dir, &source, false, false)
                }
                ModuleAction::Update {
                    source,
                    force,
                    project,
                } => module::add(&project.dir, &source, true, force),
                ModuleAction::List { project, json } => module::list(&project.dir, json),
                ModuleAction::Remove { id, project } => module::remove(&project.dir, &id),
                ModuleAction::New { id, name, project } => {
                    module::new(&project.dir, &id, name.as_deref())
                }
            },
            Command::Migrate(MigrateArgs {
                action:
                    Some(MigrateAction::Template {
                        source,
                        to,
                        force,
                        project,
                        json,
                    }),
                ..
            }) => migrate_template::run(&project.dir, &source, to, force, json),
            Command::Migrate(MigrateArgs {
                action:
                    Some(MigrateAction::Plugin {
                        file,
                        to,
                        force,
                        project,
                        json,
                    }),
                ..
            }) => migrate_plugin::run(&project.dir, &file, to, force, json),
            Command::Migrate(MigrateArgs {
                action:
                    Some(MigrateAction::Verify {
                        sitemap,
                        old,
                        export,
                        project,
                        json,
                    }),
                ..
            }) => {
                let sources = migrate::Sources {
                    sitemap: sitemap.as_deref(),
                    old: old.as_deref(),
                    export: export.as_deref(),
                };
                migrate::verify(&project.dir, sources, json).await
            }
            Command::Migrate(MigrateArgs {
                action:
                    Some(MigrateAction::Sync {
                        token,
                        finish,
                        project,
                    }),
                ..
            }) => {
                let token = token.context(
                    "pass --token from the \"Bystrex migration\" page in the old site's admin",
                )?;
                migrate_sync::run(&project.dir, &token, finish).await
            }
            Command::Migrate(MigrateArgs {
                action: None,
                url,
                token,
                dir,
                download_only,
            }) => {
                let url = url.context(
                    "specify the old site's address: bystrex migrate https://old.example --token …",
                )?;
                let token = token.context(
                    "pass --token from the \"Bystrex migration\" page in the old site's admin",
                )?;
                let dir = dir.unwrap_or_else(|| PathBuf::from("."));
                if download_only {
                    let got = migrate_run::download(&url, &token, &dir).await?;
                    for problem in &got.problems {
                        eprintln!("  {problem}");
                    }
                    println!("Export: {}", got.records.display());
                    return Ok(if got.problems.is_empty() {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::FAILURE
                    });
                }
                migrate_run::run(&url, &token, &dir).await
            }
            Command::Mcp { project } => commands::mcp(&project.dir).await,
        }
    })
}
