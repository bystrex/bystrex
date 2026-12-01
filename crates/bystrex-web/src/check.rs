//! `bystrex check`: checking a project without starting the server.
//!
//! Config and schema, syntax, static analysis and a trial render of templates in strict mode,
//! plugins (syntax and event names), schema drift from the database, redirect loops
//! and conflicts.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use bystrex_core::{Diagnostic, Project};
use serde::Serialize;
use serde_json::Value as Json;

use crate::render::{render, Body, RenderError};
use crate::sample::{self, SampleSource};
use crate::site::Site;

mod data;
mod plugins;
mod scan;
mod vars;

#[derive(Debug, Serialize)]
pub struct CheckReport {
    pub ok: bool,
    pub errors: usize,
    pub warnings: usize,
    pub elapsed_ms: f64,
    pub diagnostics: Vec<Diagnostic>,
}

pub async fn check(root: &Path) -> CheckReport {
    let started = Instant::now();
    let (project, mut diagnostics) = Project::load_lenient(root);
    let source = Arc::new(SampleSource {
        iblocks: project.iblocks.clone(),
        root: project.root.clone(),
    });
    let site = Site::build(project, Vec::new(), source, true);

    check_templates(&site, &mut diagnostics);
    plugins::check(&site.project, &mut diagnostics).await;
    data::check(&site, &mut diagnostics).await;

    let errors = diagnostics.iter().filter(|d| d.is_error()).count();
    CheckReport {
        ok: errors == 0,
        errors,
        warnings: diagnostics.len() - errors,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        diagnostics,
    }
}

/// Names of all `.html` files in the site template folder, relative to it.
fn theme_templates(theme: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![theme.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "html") {
                if let Ok(rel) = path.strip_prefix(theme) {
                    let parts: Vec<_> = rel
                        .components()
                        .map(|c| c.as_os_str().to_string_lossy())
                        .collect();
                    out.push(parts.join("/"));
                }
            }
        }
    }
    out.sort();
    out
}

/// Include areas `areas/`: syntax (BX501), untranslated places and
/// unknown blocks (BX507, BX508). The server does not read links and hidden files,
/// they get warning BX509.
fn check_areas(site: &Site, diagnostics: &mut Vec<Diagnostic>) {
    let dir = site.project.root.join(bystrex_core::areas::AREAS);
    let names = theme_templates(&dir);
    let rel = bystrex_core::areas::AREAS;
    let mut good = Vec::new();
    for name in names {
        let path = dir.join(&name);
        let hidden = name.split('/').any(|p| p.starts_with('.'));
        let link = name
            .split('/')
            .scan(dir.clone(), |at, part| {
                at.push(part);
                Some(
                    at.symlink_metadata()
                        .map_or(true, |m| m.file_type().is_symlink()),
                )
            })
            .any(|l| l);
        if hidden || link {
            diagnostics.push(
                Diagnostic::warning(
                    "BX509",
                    format!("{rel}/{name}"),
                    "the area will not be shown",
                )
                .with_hint("the server does not read links and hidden files: use a regular file"),
            );
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let full = format!("{}{rel}/{name}", crate::render::PAGE_PREFIX);
        if let Err(e) = site.env.template_from_named_str(&full, &text) {
            let error = RenderError::from_jinja(&e, 0, rel);
            diagnostics.push(template_diag("BX501", &error));
        }
        good.push(name);
    }
    scan::scan(&dir, rel, &good, diagnostics);
}

/// The closest name from `candidates` by spelling, if the typo is small.
fn nearest<'a>(name: &str, candidates: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    candidates
        .map(|c| (distance(name, c), c))
        .filter(|(d, c)| *d > 0 && *d <= 3.max(c.len() / 5))
        .min()
        .map(|(_, c)| c)
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let next = (prev + usize::from(ca != cb))
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            prev = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

fn template_diag(code: &'static str, error: &RenderError) -> Diagnostic {
    let file = error
        .file
        .clone()
        .unwrap_or_else(|| "local/templates".to_owned());
    Diagnostic::error(code, file, error.message.clone()).at_line(error.line)
}

fn check_templates(site: &Site, diagnostics: &mut Vec<Diagnostic>) {
    let project = &site.project;
    let names = theme_templates(&project.template_dir());
    let template = project.template_rel();

    // 1. Syntax of every theme template.
    let mut broken = HashSet::new();
    for name in &names {
        if let Err(e) = site.env.get_template(name) {
            let error = RenderError::from_jinja(&e, 0, &template);
            broken.insert(error.file.clone().unwrap_or_default());
            diagnostics.push(template_diag("BX501", &error));
        }
    }

    scan::scan(&project.template_dir(), &template, &names, diagnostics);
    check_areas(site, diagnostics);

    // 2. A trial render in strict mode on sample data; it also records
    // which template renders with which data, for static analysis.
    let mut uses: Vec<vars::Use> = Vec::new();
    let mut trial = |body: Body, ctx: Json, needed_by: &str, iblock: Option<usize>| {
        let keys: Vec<String> = ctx
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        match &body {
            Body::Template(name) => uses.push(vars::Use {
                template: name.clone(),
                keys,
                iblock,
            }),
            Body::Page(index) => {
                if let Some(page) = project.pages.get(*index) {
                    let keys = keys.into_iter().chain(["content".to_owned()]).collect();
                    uses.push(vars::Use {
                        template: page.layout().to_owned(),
                        keys,
                        iblock: None,
                    });
                }
            }
        }
        if let Body::Template(name) = &body {
            if !names.contains(name) {
                diagnostics.push(
                    Diagnostic::error(
                        "BX502",
                        format!("{template}/{name}"),
                        format!("template not found; it is needed for: {needed_by}"),
                    )
                    .with_hint("create the file or set another template in the infoblock schema"),
                );
                return;
            }
        }
        if let Err(error) = render(&site.env, project, &project.template_rel(), &body, &ctx) {
            // The syntax error was already reported as BX501.
            if !broken.contains(error.file.as_deref().unwrap_or_default()) {
                diagnostics.push(template_diag("BX503", &error).with_hint(
                    "the trial render runs in strict mode: accessing a missing \
                     variable or property is an error",
                ));
            }
        }
    };

    for (index, iblock) in project.iblocks.iter().enumerate() {
        let who = format!("infoblock \"{}\"", iblock.code());
        if iblock.header.url_list.is_some() {
            let ctx = sample::list_ctx(project, index, false);
            trial(
                Body::Template(iblock.template_list()),
                ctx,
                &who,
                Some(index),
            );
        }
        if iblock.header.url_section.is_some() {
            let ctx = sample::list_ctx(project, index, true);
            trial(
                Body::Template(iblock.template_list()),
                ctx,
                &who,
                Some(index),
            );
        }
        if iblock.header.url_element.is_some() {
            let ctx = sample::element_ctx(project, index);
            trial(
                Body::Template(iblock.template_element()),
                ctx,
                &who,
                Some(index),
            );
        }
    }
    for index in 0..project.pages.len() {
        trial(
            Body::Page(index),
            sample::page_ctx(project, index),
            "pages from pages/",
            None,
        );
    }
    if project.config.search.url.is_some() {
        let ctx = sample::search_ctx(project);
        trial(
            Body::Template("search.html".to_owned()),
            ctx,
            "search ([search] url in bystrex.toml)",
            None,
        );
        // A custom suggestion template is optional: without it the built-in one works.
        let suggest = crate::view_search::SUGGEST_TEMPLATE;
        if names.iter().any(|n| n == suggest) {
            trial(
                Body::Template(suggest.to_owned()),
                sample::suggest_ctx(project),
                "search suggestions",
                None,
            );
        }
    }
    if names.iter().any(|n| n == "404.html") {
        let ctx = sample::not_found_ctx(project);
        trial(
            Body::Template("404.html".to_owned()),
            ctx,
            "the 404 page",
            None,
        );
    } else {
        diagnostics.push(Diagnostic::warning(
            "BX505",
            format!("{template}/404.html"),
            "no template — missing pages get the built-in 404 page",
        ));
    }
    // 3. Static analysis: properties and variables in all template branches.
    vars::check(site, &names, &broken, &uses, diagnostics);
    diagnostics.dedup();
}
