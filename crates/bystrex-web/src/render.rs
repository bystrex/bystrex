//! The MiniJinja environment and rendering with a detailed error instead of a crash.

use std::path::Path;
use std::sync::Arc;

use bystrex_core::pages::{Page, PageFormat};
use bystrex_core::Project;
use minijinja::value::Serde;
use minijinja::{Environment, UndefinedBehavior, Value};
use serde_json::Value as Json;

use crate::blocks::{block_function, DataSource};

/// Built-in block templates: `(component, template)`.
const BUILTIN_BLOCKS: &[(&str, &str)] = &[
    ("form", include_str!("../templates/form.html")),
    ("news.list", include_str!("../templates/news.list.html")),
    ("news.detail", include_str!("../templates/news.detail.html")),
    ("search.page", include_str!("../templates/search.page.html")),
    ("main.share", include_str!("../templates/main.share.html")),
    (
        "sale.basket.basket",
        include_str!("../templates/sale.basket.basket.html"),
    ),
    (
        "sale.basket.basket.line",
        include_str!("../templates/sale.basket.basket.line.html"),
    ),
    (
        "sale.order.ajax",
        include_str!("../templates/sale.order.ajax.html"),
    ),
];

/// The built-in `bx:search.title` template: the form and the suggestion response.
const BUILTIN_TITLE: &[(&str, &str)] = &[
    (
        "template.html",
        include_str!("../templates/search.title/template.html"),
    ),
    (
        "ajax.html",
        include_str!("../templates/search.title/ajax.html"),
    ),
];

/// Built-in template pages of the complex `bx:news`: `(page, template)`.
const BUILTIN_NEWS: &[(&str, &str)] = &[
    ("news", include_str!("../templates/news/news.html")),
    ("section", include_str!("../templates/news/section.html")),
    ("detail", include_str!("../templates/news/detail.html")),
    ("search", include_str!("../templates/news/search.html")),
];

/// A template error: where and what broke.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderError {
    /// The file relative to the project root: `local/templates/main/news.html`, `pages/about.html`.
    pub file: Option<String>,
    pub line: Option<u32>,
    pub message: String,
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (&self.file, self.line) {
            (Some(file), Some(line)) => write!(f, "{file}:{line}: {}", self.message),
            (Some(file), None) => write!(f, "{file}: {}", self.message),
            _ => write!(f, "{}", self.message),
        }
    }
}

/// The page template name inside the environment; real theme templates are not named this way.
pub(crate) const PAGE_PREFIX: &str = "pages:";

impl RenderError {
    /// `template` is the site template folder from the project root (`local/templates/main`).
    pub fn from_jinja(error: &minijinja::Error, line_offset: u32, template: &str) -> Self {
        // A cause deeper in the chain is more precise: the error in the block, not in the call line.
        let mut root = error;
        let mut source = std::error::Error::source(error);
        while let Some(inner) = source.and_then(|s| s.downcast_ref::<minijinja::Error>()) {
            if inner.name().is_some() {
                root = inner;
            }
            source = std::error::Error::source(inner);
        }
        let message = match root.detail() {
            Some(detail) => format!("{}: {detail}", root.kind()),
            None => root.kind().to_string(),
        };
        let (file, offset) = match root.name() {
            Some(name) => match name.strip_prefix(PAGE_PREFIX) {
                Some(page) => (Some(page.to_owned()), line_offset),
                None => (Some(format!("{template}/{name}")), 0),
            },
            None => (None, 0),
        };
        Self {
            file,
            line: root
                .line()
                .and_then(|l| u32::try_from(l).ok())
                .map(|l| l + offset),
            message,
        }
    }
}

/// HTML escaping of strings without encoding `/`: addresses in markup stay
/// readable. Everything that is not a string is formatted by MiniJinja.
fn html_formatter(
    out: &mut minijinja::Output,
    state: &mut minijinja::State,
    value: &Value,
) -> Result<(), minijinja::Error> {
    let html = matches!(state.auto_escape(), minijinja::AutoEscape::Html);
    match value.as_str() {
        Some(text) if html && !value.is_safe() => {
            let mut rest = text;
            while let Some(at) = rest.find(['&', '<', '>', '"', '\'']) {
                out.write_str(&rest[..at])?;
                out.write_str(match rest.as_bytes()[at] {
                    b'&' => "&amp;",
                    b'<' => "&lt;",
                    b'>' => "&gt;",
                    b'"' => "&quot;",
                    _ => "&#x27;",
                })?;
                rest = &rest[at + 1..];
            }
            out.write_str(rest)?;
            Ok(())
        }
        _ => minijinja::escape_formatter(out, state, value),
    }
}

/// The template loader: the site template folder, then the shared `local/templates/.default/`,
/// as in Bitrix. Unlike the one built into MiniJinja, it allows the `.default` folder
/// (the default component template); other segments with a dot (`..`, hidden files)
/// are forbidden.
fn template_loader(
    dirs: Vec<std::path::PathBuf>,
    components: std::path::PathBuf,
) -> impl Fn(&str) -> Result<Option<String>, minijinja::Error> + Send + Sync + 'static {
    move |name| {
        // A template from an own component's folder: `@own/acme/promo/.default/template.html`
        // → `local/components/acme/promo/templates/.default/template.html`.
        let own;
        let (name, dirs): (&str, &[std::path::PathBuf]) =
            match name.strip_prefix(crate::own_component::OWN_PREFIX) {
                Some(rest) => {
                    let mut parts = rest.splitn(3, '/');
                    let (Some(ns), Some(local), Some(tail)) =
                        (parts.next(), parts.next(), parts.next())
                    else {
                        return Ok(None);
                    };
                    if bystrex_core::layout::own_component(&format!("{ns}:{local}")).is_none() {
                        return Ok(None);
                    }
                    own = [components.join(ns).join(local).join("templates")];
                    (tail, &own)
                }
                None => (name, &dirs),
            };
        let mut rel = std::path::PathBuf::new();
        for segment in name.split('/') {
            let hidden = segment.starts_with('.')
                && segment != bystrex_core::layout::DEFAULT_COMPONENT_TEMPLATE;
            if segment.is_empty() || hidden || segment.contains('\\') {
                return Ok(None);
            }
            rel.push(segment);
        }
        for dir in dirs {
            match std::fs::read_to_string(dir.join(&rel)) {
                Ok(text) => return Ok(Some(text)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => {
                    return Err(minijinja::Error::new(
                        minijinja::ErrorKind::InvalidOperation,
                        format!("could not read template {name}"),
                    )
                    .with_source(e))
                }
            }
        }
        Ok(None)
    }
}

/// The environment of site template `template` (the `local/templates/<template>/` folder).
pub fn build_env(
    project: Arc<Project>,
    template: &str,
    source: Arc<dyn DataSource>,
    strict: bool,
) -> Environment<'static> {
    let mut env = Environment::new();
    let dir = project.template_dir_of(template);
    let shared = project.template_dir_of(bystrex_core::layout::DEFAULT_COMPONENT_TEMPLATE);
    env.set_loader(template_loader(
        vec![dir.clone(), shared.clone()],
        project.root.join(bystrex_core::layout::COMPONENTS),
    ));
    env.add_global(
        "SITE_TEMPLATE_PATH",
        bystrex_core::layout::template_path(template),
    );
    env.set_formatter(html_formatter);
    env.set_undefined_behavior(if strict {
        UndefinedBehavior::Strict
    } else {
        UndefinedBehavior::Lenient
    });
    env.set_auto_escape_callback(|_| minijinja::AutoEscape::Html);
    // The search suggestion works even with a theme that has no template of its own.
    let suggest = crate::view_search::SUGGEST_TEMPLATE;
    if !dir.join(suggest).is_file() && !shared.join(suggest).is_file() {
        let builtin = include_str!("../templates/search.title.html");
        if let Err(error) = env.add_template(suggest, builtin) {
            tracing::error!(%error, "the built-in search suggestion template is not parsed");
        }
    }
    // Blocks with a built-in template: the site template may replace it with its own.
    for (name, builtin) in BUILTIN_BLOCKS {
        let path = bystrex_core::layout::component_template(name);
        if !dir.join(&path).is_file() && !shared.join(&path).is_file() {
            if let Err(error) = env.add_template_owned(path, *builtin) {
                tracing::error!(%error, block = name, "the built-in block template is not parsed");
            }
        }
    }
    for (file, builtin) in BUILTIN_TITLE {
        let path = format!("{}/{file}", crate::component_block::TITLE_DEFAULT);
        if !dir.join(&path).is_file() && !shared.join(&path).is_file() {
            if let Err(error) = env.add_template_owned(path, *builtin) {
                tracing::error!(%error, file, "the built-in bx:search.title template is not parsed");
            }
        }
    }
    for (page, builtin) in BUILTIN_NEWS {
        let path = format!("{}/{page}.html", crate::component_block::NEWS_DEFAULT);
        if !dir.join(&path).is_file() && !shared.join(&path).is_file() {
            if let Err(error) = env.add_template_owned(path, *builtin) {
                tracing::error!(%error, page, "the built-in bx:news page is not parsed");
            }
        }
    }
    // Pages from `pages/` are compiled once, not on every request.
    for page in project
        .pages
        .iter()
        .filter(|p| p.format == PageFormat::Html)
    {
        let name = format!("{PAGE_PREFIX}{}", page.file);
        // A page that does not compile reports its error when requested.
        let _ = env.add_template_owned(name, page.body.clone());
    }
    env.add_function("block", block_function(project, source));
    crate::migrate_fns::register(&mut env, vec![dir.clone(), shared.clone()]);
    crate::migrate_text::register(&mut env);
    crate::views::register(&mut env);
    crate::chain::register(&mut env);
    crate::jsonld::register(&mut env);
    env.add_function(
        "edit_area",
        |state: &minijinja::State, item: minijinja::Value| crate::edit_area::area(state, &item),
    );
    env
}

/// What we render: a theme template or a page from `pages/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Template(String),
    Page(usize),
}

/// `template` is the template folder from the project root, for error messages.
pub fn render(
    env: &Environment<'_>,
    project: &Project,
    template: &str,
    body: &Body,
    ctx: &Json,
) -> Result<String, RenderError> {
    render_page_with_effects(env, project, template, body, ctx).map(|(html, _)| html)
}

/// The same as [`render`], plus what components reported to the page: the 404 status.
pub fn render_page_with_effects(
    env: &Environment<'_>,
    project: &Project,
    template: &str,
    body: &Body,
    ctx: &Json,
) -> Result<(String, crate::assets::Effects), RenderError> {
    // Component template styles and scripts go into the `<head>` of the finished page.
    let assets = crate::assets::collect();
    let html = render_body(env, project, template, body, ctx)?;
    // A chain item was added below its output: a second pass with the finished list.
    if let Some(chain) = assets.late_chain() {
        drop(assets);
        let assets = crate::assets::collect_with_chain(chain);
        let html = render_body(env, project, template, body, ctx)?;
        return Ok(assets.finish(html));
    }
    Ok(assets.finish(html))
}

fn render_body(
    env: &Environment<'_>,
    project: &Project,
    template: &str,
    body: &Body,
    ctx: &Json,
) -> Result<String, RenderError> {
    match body {
        Body::Template(name) => env
            .get_template(name)
            .and_then(|t| t.render(Value::from(Serde(ctx))))
            .map_err(|e| RenderError::from_jinja(&e, 0, template)),
        Body::Page(index) => match project.pages.get(*index) {
            Some(page) => render_page(env, page, ctx, template),
            None => Err(RenderError {
                file: None,
                line: None,
                message: "page not found".to_owned(),
            }),
        },
    }
}

/// Only the template's `{% block <name> %}` block, for an HTMX response.
/// `None` means the template has no such block, a full render is needed.
pub fn render_block(
    env: &Environment<'_>,
    template_dir: &str,
    body: &Body,
    block: &str,
    ctx: &Json,
) -> Option<Result<String, RenderError>> {
    let Body::Template(name) = body else {
        return None;
    };
    let template = env.get_template(name).ok()?;
    let result = template
        .render_captured(Serde(ctx))
        .and_then(|mut rendered| rendered.with_state_mut(|state| state.render_block(block)));
    match result {
        Err(e) if e.kind() == minijinja::ErrorKind::UnknownBlock => None,
        other => Some(other.map_err(|e| RenderError::from_jinja(&e, 0, template_dir))),
    }
}

fn render_page(
    env: &Environment<'_>,
    page: &Page,
    ctx: &Json,
    template: &str,
) -> Result<String, RenderError> {
    // The context is converted for the templates once: the body and the layout share it.
    let value = Value::from(Serde(ctx));
    let content = match page.format {
        PageFormat::Markdown => markdown(&page.body),
        PageFormat::Html => {
            let name = format!("{PAGE_PREFIX}{}", page.file);
            // Compiled with the environment; compiled here only to report its error.
            env.get_template(&name)
                .or_else(|_| env.template_from_named_str(&name, &page.body))
                .and_then(|t| t.render(&value))
                .map_err(|e| RenderError::from_jinja(&e, page.body_line_offset, template))?
        }
    };
    let content = Value::from_safe_string(content);
    // The title and meta tags set by body components.
    let meta = crate::assets::with_meta(|m| m.clone()).unwrap_or_default();
    let value = match crate::component_effects::seo(ctx, &meta) {
        Some(patched) => Value::from(Serde(&patched)),
        None => value,
    };
    env.get_template(page.layout())
        .and_then(|t| t.render(minijinja::context! { content, ..value }))
        .map_err(|e| RenderError::from_jinja(&e, 0, template))
}

fn markdown(source: &str) -> String {
    let mut html = String::with_capacity(source.len() * 3 / 2);
    pulldown_cmark::html::push_html(&mut html, pulldown_cmark::Parser::new(source));
    html
}

/// A few source lines around the error line, for the error page.
pub fn source_fragment(root: &Path, error: &RenderError) -> Option<String> {
    let (file, line) = (error.file.as_ref()?, error.line? as usize);
    let text = std::fs::read_to_string(root.join(file)).ok()?;
    let from = line.saturating_sub(4);
    let mut out = String::new();
    for (i, src) in text.lines().enumerate().skip(from).take(7) {
        let marker = if i + 1 == line { ">" } else { " " };
        out.push_str(&format!("{marker} {:>4} | {src}\n", i + 1));
    }
    Some(out)
}
