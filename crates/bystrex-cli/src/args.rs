//! Arguments of the `migrate`, `schema`, `user` and `module` subcommands.

use std::path::PathBuf;

use clap::Subcommand;

use crate::ProjectArgs;

#[derive(Debug, clap::Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct MigrateArgs {
    #[command(subcommand)]
    pub(crate) action: Option<MigrateAction>,
    /// Address of the previous site with the bystrex.migrate module: https://old.example
    pub(crate) url: Option<String>,
    /// One-time token from the "Migrate to Bystrex" page in the previous site's admin
    #[arg(long, env = "BYSTREX_MIGRATE_TOKEN", hide_env_values = true)]
    pub(crate) token: Option<String>,
    /// Directory of the new site (created); the current one by default
    pub(crate) dir: Option<PathBuf>,
    /// Only download the export (data/migrate/records.ndjson and data/upload/),
    /// without a project or import
    #[arg(long)]
    pub(crate) download_only: bool,
}

#[derive(Debug, Subcommand)]
pub enum MigrateAction {
    /// Open every previous address on the new site: 200 or a redirect to an
    /// existing page, titles match the export. Report:
    /// data/migration-report.html; exit code 1 means some addresses are lost
    Verify {
        /// sitemap.xml of the previous site: its addresses are checked too
        #[arg(long)]
        sitemap: Option<PathBuf>,
        /// Address of the previous site: title, h1 and description are compared with it live
        #[arg(long)]
        old: Option<String>,
        /// The export file of the migration: its prices are compared with the catalog
        #[arg(long)]
        export: Option<PathBuf>,
        #[command(flatten)]
        project: ProjectArgs,
        #[arg(long)]
        json: bool,
    },
    /// Carry over changes made on the previous site after the migration:
    /// new and changed records, deletions
    Sync {
        /// Token from the "Migrate to Bystrex" page (a new one if the previous one expired)
        #[arg(long, env = "BYSTREX_MIGRATE_TOKEN", hide_env_values = true)]
        token: Option<String>,
        /// Final sync before switching the domain: revoke the token and stop the change log
        #[arg(long)]
        finish: bool,
        #[command(flatten)]
        project: ProjectArgs,
    },
    /// Translate a Bitrix component template (template.php, lang, styles) into a Jinja template.
    /// What is not translated is marked `MIGRATE:` and listed in MIGRATION.md; exit code 1 if there are such places
    Template {
        /// Component template folder with template.php, or a custom component folder
        /// (component.php or class.php), in which case its logic and all its templates
        source: PathBuf,
        /// Where to write; by default components/bx/<component>/<template> of the site template,
        /// or for a custom component its folder in local/components/
        #[arg(long)]
        to: Option<PathBuf>,
        /// Overwrite existing files
        #[arg(long)]
        force: bool,
        #[command(flatten)]
        project: ProjectArgs,
        #[arg(long)]
        json: bool,
    },
    /// Parse a site PHP file (init.php and its includes) and write a draft plugin
    /// local/php_interface/<name>.js
    Plugin {
        /// Site PHP file
        #[arg(value_name = "FILE.php")]
        file: PathBuf,
        /// Where to write the draft
        #[arg(long)]
        to: Option<PathBuf>,
        /// Overwrite existing files
        #[arg(long)]
        force: bool,
        #[command(flatten)]
        project: ProjectArgs,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum SchemaAction {
    /// Show the plan: what will be added, changed and what will lose data
    Plan {
        #[command(flatten)]
        project: ProjectArgs,
        #[arg(long)]
        json: bool,
    },
    /// Apply the schema from files to the database
    Apply {
        #[command(flatten)]
        project: ProjectArgs,
        /// Also apply changes that lose data (removing properties and infoblocks with data)
        #[arg(long)]
        allow_destructive: bool,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum UserAction {
    /// Add a user. The password comes from BYSTREX_PASSWORD or the first line of stdin
    Add {
        login: String,
        #[arg(long, default_value = "")]
        email: String,
        /// Add to the "Administrators" group
        #[arg(long)]
        admin: bool,
        #[command(flatten)]
        project: ProjectArgs,
    },
    /// Change a password. The password comes from BYSTREX_PASSWORD or stdin; the user's sessions are closed
    Passwd {
        login: String,
        #[command(flatten)]
        project: ProjectArgs,
    },
}

#[derive(Debug, Subcommand)]
pub enum ModuleAction {
    /// Install a module from a folder (layout local/modules/<vendor>.<module>/)
    Add {
        /// Module folder with install/module.toml
        source: PathBuf,
        #[command(flatten)]
        project: ProjectArgs,
    },
    /// Update an installed module from the folder of a new version
    Update {
        source: PathBuf,
        /// Replace even if the version is not newer
        #[arg(long)]
        force: bool,
        #[command(flatten)]
        project: ProjectArgs,
    },
    /// Installed modules, versions and whether files changed after installation
    List {
        #[command(flatten)]
        project: ProjectArgs,
        #[arg(long)]
        json: bool,
    },
    /// Remove a module; its settings are kept
    Remove {
        id: String,
        #[command(flatten)]
        project: ProjectArgs,
    },
    /// Create a module skeleton vendor.module
    New {
        id: String,
        /// Module name
        #[arg(long)]
        name: Option<String>,
        #[command(flatten)]
        project: ProjectArgs,
    },
}
