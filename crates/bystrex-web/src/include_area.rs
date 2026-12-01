//! The `bx:main.include` block: an include area from `areas/` or the site template
//! folder (`bystrex_core::areas`).
//!
//! An area is the site owner's Jinja template, like a page from `pages/`: it sees
//! page variables and can call blocks. Nesting is limited so that
//! an area that includes itself does not crash the server.

use std::cell::Cell;

use bystrex_core::areas::{self, Lookup, Show, MAX_AREA};
use bystrex_core::Project;
use minijinja::value::Kwargs;
use minijinja::{Error, ErrorKind, State, Value};

/// The depth of nested areas.
const MAX_NESTING: usize = 8;

thread_local! {
    static NESTING: Cell<usize> = const { Cell::new(0) };
}

/// The nesting counter for the duration of one area render.
struct Nested;

impl Nested {
    fn enter() -> Option<Self> {
        NESTING.with(|n| {
            let depth = n.get();
            (depth < MAX_NESTING).then(|| {
                n.set(depth + 1);
                Nested
            })
        })
    }
}

impl Drop for Nested {
    fn drop(&mut self) {
        NESTING.with(|n| n.set(n.get().saturating_sub(1)));
    }
}

fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidOperation, message.into())
}

/// A string call parameter; Bitrix values are strings.
fn param(kwargs: &Kwargs, key: &str) -> Result<Option<String>, Error> {
    let value: Option<Value> = kwargs.get(key)?;
    Ok(value
        .filter(|v| !v.is_none() && !v.is_undefined())
        .map(|v| v.to_string()))
}

/// A string field of a page variable: `request.path`, `site.dir`.
fn attr(state: &State, var: &str, key: &str) -> String {
    state
        .lookup(var)
        .and_then(|v| v.get_attr(key).ok())
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub(crate) fn render(project: &Project, state: &State, kwargs: &Kwargs) -> Result<Value, Error> {
    let show = param(kwargs, "AREA_FILE_SHOW")?.unwrap_or_default();
    let show = Show::parse(&show).ok_or_else(|| {
        invalid(format!(
            "AREA_FILE_SHOW: {show:?} — expected page, sect or file"
        ))
    })?;
    let suffix = param(kwargs, "AREA_FILE_SUFFIX")?.unwrap_or_else(|| "inc".to_owned());
    let recursive = param(kwargs, "AREA_FILE_RECURSIVE")?.is_none_or(|v| v == "Y");
    let path = param(kwargs, "PATH")?.unwrap_or_default();
    kwargs.assert_all_used()?;
    let site_dir = attr(state, "site", "dir");
    let path = path.replace("#SITE_DIR#", &site_dir);
    let current = attr(state, "request", "path");
    let lookup = Lookup {
        show,
        suffix: &suffix,
        recursive,
        path: &path,
        current: &current,
    };
    let Some((rel, file)) = areas::find(&project.root, &lookup) else {
        return Ok(Value::from_safe_string(String::new()));
    };
    let too_big = std::fs::metadata(&file).map_or(true, |m| m.len() > MAX_AREA as u64);
    if too_big {
        return Err(invalid(format!("{rel}: larger than 1 MB")));
    }
    let text = std::fs::read_to_string(&file).map_err(|e| invalid(format!("{rel}: {e}")))?;
    let Some(_nested) = Nested::enter() else {
        return Err(invalid(format!(
            "{rel}: include areas are nested deeper than {MAX_NESTING} levels"
        )));
    };
    let name = format!("{}{rel}", crate::render::PAGE_PREFIX);
    let template = state.env().template_from_named_str(&name, &text)?;
    let html = template.render(minijinja::context! {
        request => state.lookup("request").unwrap_or_default(),
        site => state.lookup("site").unwrap_or_default(),
        seo => state.lookup("seo").unwrap_or_default(),
        bx_edit => crate::edit_area::enabled(state),
    })?;
    Ok(crate::edit_area::area_frame(state, &rel, html))
}
