//! The site loaded into memory: the project from files + the template environment + address indexes.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::SystemTime;

use bystrex_core::urlmask::{decode_path, MaskVars};
use bystrex_core::{Diagnostic, Project};
use bystrex_search::SearchIndex;
use minijinja::Environment;

use crate::blocks::DataSource;
use crate::render::build_env;

pub struct Site {
    pub project: Arc<Project>,
    pub diagnostics: Vec<Diagnostic>,
    /// The default site template environment.
    pub env: Environment<'static>,
    /// Environments of other templates: other sites and template selection conditions.
    pub envs: HashMap<String, Environment<'static>>,
    /// Infoblock id in the database → index in `project.iblocks`.
    pub iblock_ids: HashMap<i64, usize>,
    /// Infoblock list address → index in `project.iblocks`.
    pub list_urls: HashMap<String, usize>,
    pub page_urls: HashMap<String, usize>,
    pub page_legacy: HashMap<String, usize>,
    /// SEF complex component folders (`bx:news` with `SEF_FOLDER`) → the page
    /// with the component; longer folders first.
    pub page_folders: Vec<(String, usize)>,
    /// The search index; `None` means the filter and search are disabled (the index is unavailable).
    pub search: Option<Arc<SearchIndex>>,
    /// Tailwind CSS per template: `<template>/tailwind.css`.
    pub styles: crate::tailwind::Styles,
    /// Resolved request addresses; `None` resolves every request anew.
    pub routes: Option<crate::resolve::Routes>,
    /// Built page views; `None` builds every view anew.
    pub views: Option<crate::view::Views>,
}

impl Site {
    pub fn build(
        project: Project,
        diagnostics: Vec<Diagnostic>,
        source: Arc<dyn DataSource>,
        strict: bool,
    ) -> Self {
        let project = Arc::new(project);
        let mut list_urls = HashMap::new();
        for index in 0..project.iblocks.len() {
            if let Some(url) = list_url(&project, index) {
                list_urls.insert(url, index);
            }
        }
        let mut page_urls = HashMap::new();
        let mut page_legacy = HashMap::new();
        for (index, page) in project.pages.iter().enumerate() {
            page_urls.insert(page.url.clone(), index);
            if let Some(legacy) = &page.legacy_path {
                page_legacy.insert(decode_path(legacy), index);
            }
        }
        let page_folders = sef_folders(&project);
        let styles = crate::tailwind::build(&project);
        for problem in &styles.problems {
            tracing::warn!("{problem}");
        }
        let main = project.config.site().template().to_owned();
        let envs = project
            .config
            .templates()
            .into_iter()
            .filter(|t| *t != main)
            .map(|t| {
                let env = build_env(project.clone(), &t, source.clone(), strict);
                (t, env)
            })
            .collect();
        Self {
            env: build_env(project.clone(), &main, source, strict),
            envs,
            project,
            diagnostics,
            iblock_ids: HashMap::new(),
            list_urls,
            page_urls,
            page_legacy,
            page_folders,
            search: None,
            styles,
            routes: None,
            views: None,
        }
    }
}

/// Pages with a complex component in SEF mode: addresses inside
/// `SEF_FOLDER` are parsed by the component, like a `urlrewrite.php` rule in Bitrix.
fn sef_folders(project: &Project) -> Vec<(String, usize)> {
    use bystrex_core::block_call::{find, Arg};
    let mut out = Vec::new();
    for (index, page) in project.pages.iter().enumerate() {
        for call in find(&page.body) {
            if bystrex_core::layout::core_component(&call.name) != "news" {
                continue;
            }
            let text = |key: &str| match call.arg(key) {
                Some(Arg::Str(s)) => Some(s.clone()),
                _ => None,
            };
            let sef = text("SEF_MODE").is_some_and(|m| m.trim().eq_ignore_ascii_case("Y"));
            let folder = text("SEF_FOLDER").and_then(|f| crate::compat::news_route::sef_folder(&f));
            if let (true, Some(folder)) = (sef, folder) {
                if !out.iter().any(|(f, _)| *f == folder) {
                    out.push((folder, index));
                }
            }
        }
    }
    out.sort_by_key(|(folder, _): &(String, usize)| std::cmp::Reverse(folder.len()));
    out
}

impl Site {
    /// The complex component page whose SEF folder contains `path`.
    /// An own page at an exact address inside the folder takes precedence over the component.
    pub fn folder_page(&self, path: &str) -> Option<usize> {
        let (_, owner) = self
            .page_folders
            .iter()
            .find(|(folder, _)| path.starts_with(folder.as_str()))?;
        Some(self.page_urls.get(path).copied().unwrap_or(*owner))
    }

    /// The template environment by name; an unknown one gives the default template.
    pub fn env_of(&self, template: &str) -> &Environment<'static> {
        self.envs.get(template).unwrap_or(&self.env)
    }
}

/// The infoblock list address by the `url_list` mask.
pub fn list_url(project: &Project, index: usize) -> Option<String> {
    let mask = project.iblocks.get(index)?.list_mask()?;
    let schema = project.iblocks.get(index)?;
    let config = &project.config;
    // The infoblock site is the first of its sites, like `#SITE_DIR#` in element addresses.
    let site = schema
        .header
        .sites
        .first()
        .and_then(|id| config.site_by_id(id))
        .unwrap_or_else(|| config.site());
    Some(mask.render_path(&MaskVars {
        site_dir: &site.site_dir,
        lang: &site.lang,
        iblock_type_id: schema.header.type_id.as_deref().unwrap_or(""),
        iblock_code: &schema.header.code,
        iblock_external_id: schema.header.xml_id.as_deref().unwrap_or(""),
        ..MaskVars::default()
    }))
}

/// The project files fingerprint: the file count and the latest modification time.
/// In dev mode it tells when the project should be reread.
pub fn fingerprint(root: &Path) -> (u64, Option<SystemTime>) {
    let mut count = 0u64;
    let mut latest: Option<SystemTime> = None;
    let mut stack = vec![root.join("bystrex.toml")];
    for dir in ["schema", "menu", "pages", "local"] {
        stack.push(root.join(dir));
    }
    while let Some(path) = stack.pop() {
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if path.ends_with(bystrex_core::codegen::DTS_FILE) {
            // The core itself writes this file; its change is no reason to reread the project.
            continue;
        }
        if meta.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&path) {
                stack.extend(entries.flatten().map(|e| e.path()));
            }
            continue;
        }
        count += 1;
        if let Ok(modified) = meta.modified() {
            latest = Some(latest.map_or(modified, |l| l.max(modified)));
        }
    }
    (count, latest)
}
