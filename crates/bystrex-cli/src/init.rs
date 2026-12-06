//! `bystrex init`: the sample site embedded in the binary.

use std::path::Path;

use anyhow::{bail, Context};
use bystrex_db::{project_import, Db};

macro_rules! site_files {
    ($($path:literal),* $(,)?) => {
        &[$(($path, include_str!(concat!("../templates/site/", $path)))),*]
    };
}

/// Files of the `site` template: path in the project and contents.
const SITE: &[(&str, &str)] = site_files![
    "AGENTS.md",
    "bystrex.toml",
    "schema/news.toml",
    "menu/top.toml",
    "forms/feedback.toml",
    "pages/index.html",
    "pages/about.md",
    "pages/feedback.html",
    "local/templates/main/layout.html",
    "local/templates/main/page.html",
    "local/templates/main/news.html",
    "local/templates/main/news.element.html",
    "local/templates/main/404.html",
    "local/templates/main/search.html",
    "local/templates/main/search.title.html",
    "local/templates/main/components/bx/menu/.default/template.html",
    "local/templates/main/components/bx/breadcrumbs/.default/template.html",
    "local/templates/main/components/bx/iblock.list/.default/template.html",
    "local/templates/main/components/bx/iblock.sections/.default/template.html",
    "local/templates/main/components/bx/iblock.filter/.default/template.html",
    "local/templates/main/components/bx/search/.default/template.html",
    "local/templates/main/template_styles.css",
    "local/templates/main/favicon.svg",
    "local/templates/main/tailwind.toml",
    "local/templates/main/js/htmx.min.js",
];
const GITIGNORE: &str = include_str!("../templates/site/gitignore");
/// Starter data in the same open format as `bystrex import`.
const SEED: &str = include_str!("../templates/site/seed.json");

pub const TEMPLATES: &[&str] = &["site"];

fn write(path: &Path, text: &str) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("could not create directory {}", parent.display()))?;
    }
    std::fs::write(path, text).with_context(|| format!("could not write {}", path.display()))
}

/// Creates a site in the directory `dir` and fills the database with starter data.
pub async fn run(dir: &Path, template: &str) -> anyhow::Result<()> {
    if template != "site" {
        bail!(
            "template \"{template}\" does not exist; available: {}",
            TEMPLATES.join(", ")
        );
    }
    if dir.exists() {
        let occupied = std::fs::read_dir(dir)
            .with_context(|| format!("could not read {}", dir.display()))?
            .next()
            .is_some();
        if occupied {
            bail!(
                "directory {} is not empty — specify a new or empty directory",
                dir.display()
            );
        }
    }
    for (path, text) in SITE {
        write(&dir.join(path), text)?;
    }
    write(&dir.join(".gitignore"), GITIGNORE)?;

    let seed = dir.join("data").join("seed.json");
    write(&seed, SEED)?;
    let db = Db::open(&dir.join("data").join("bystrex.db")).await?;
    let outcome = project_import::import_file(&db, dir, &seed, None).await;
    db.close().await;
    std::fs::remove_file(&seed).ok();
    let outcome = outcome?;
    if outcome.report.error_count > 0 {
        bail!(
            "starter data did not load: {}",
            outcome.report.errors.join("; ")
        );
    }

    let (project, _) = bystrex_core::Project::load_lenient(dir);
    bystrex_core::codegen::write(&project).context("could not write AGENTS.md and bystrex.d.ts")?;

    println!("Site created: {}", dir.display());
    println!();
    println!("  cd {}", dir.display());
    println!("  bystrex dev        # development server at http://127.0.0.1:8080");
    println!("  bystrex check      # project check");
    Ok(())
}

/// Demo content of the sample site: absent when migrating.
const DEMO: &[&str] = &[
    "schema/news.toml",
    // Shows the SOURCE and TAGS demo properties: a migrated news infoblock gets the
    // generic detail template built from its own schema instead.
    "local/templates/main/news.element.html",
    "forms/feedback.toml",
    "pages/index.html",
    "pages/about.md",
    "pages/feedback.html",
];

/// An empty project for migration: the site template without demo data, `base_url`
/// is the previous site's address (it moves to the same domain).
pub fn bare(dir: &Path, base_url: &str, name: &str) -> anyhow::Result<()> {
    if dir.exists() {
        let occupied = std::fs::read_dir(dir)
            .with_context(|| format!("could not read {}", dir.display()))?
            .next()
            .is_some();
        if occupied {
            bail!(
                "directory {} is not empty and is not a Bystrex site — specify a new or empty directory",
                dir.display()
            );
        }
    }
    let quote = |s: &str| toml::Value::String(s.to_owned()).to_string();
    for (path, text) in SITE {
        if DEMO.contains(path) {
            continue;
        }
        let text = if *path == "bystrex.toml" {
            text.replacen("name = \"My site\"", &format!("name = {}", quote(name)), 1)
                .replacen(
                    "base_url = \"http://localhost:8080\"",
                    &format!("base_url = {}", quote(base_url)),
                    1,
                )
        } else if *path == "menu/top.toml" {
            // An empty menu: the migration writes the previous site's menu in its place.
            bystrex_core::menu::Menu::default().to_toml()?
        } else {
            (*text).to_owned()
        };
        write(&dir.join(path), &text)?;
    }
    write(&dir.join(".gitignore"), GITIGNORE)
}

/// A placeholder home page if the previous site did not export its own: without it `/` is 404.
pub fn ensure_index(dir: &Path) -> anyhow::Result<bool> {
    let pages = dir.join("pages");
    let has = ["index.html", "index.md"]
        .iter()
        .any(|n| pages.join(n).exists());
    if has {
        return Ok(false);
    }
    write(
        &pages.join("index.html"),
        "---\ntitle: Home\n---\n<h1>The site has moved</h1>\n\
         <p>The old site did not export a home page: replace the pages/index.html file.</p>\n",
    )?;
    Ok(true)
}

/// List template for a migrated infoblock: a generic one, like the sample site news.
const IBLOCK_LIST: &str = include_str!("../templates/site/local/templates/main/news.html");
/// Detail template: all properties in a row, not tied to news codes.
const IBLOCK_ELEMENT: &str = include_str!("../templates/migrate/iblock.element.html");

/// Writes list and detail templates for infoblocks that lack them in the site
/// template: without them pages of migrated records would not open.
pub fn iblock_templates(dir: &Path) -> anyhow::Result<Vec<String>> {
    let (project, _) = bystrex_core::Project::load_lenient(dir);
    let theme = project.template_dir();
    let mut written = Vec::new();
    for iblock in &project.iblocks {
        for (name, text) in [
            (iblock.template_list(), IBLOCK_LIST),
            (iblock.template_element(), IBLOCK_ELEMENT),
        ] {
            // The template name comes from the export: only a plain file name in the theme folder.
            let simple = !name.is_empty()
                && name.ends_with(".html")
                && !name.contains(['/', '\\'])
                && !name.starts_with('.');
            let path = theme.join(&name);
            if simple && !path.exists() {
                write(&path, text)?;
                written.push(name);
            }
        }
    }
    Ok(written)
}

/// The `bystrex init` skeleton file at a project path: shows whether the file was edited.
pub(crate) fn scaffold(path: &str) -> Option<&'static str> {
    SITE.iter().find(|(p, _)| *p == path).map(|(_, text)| *text)
}
