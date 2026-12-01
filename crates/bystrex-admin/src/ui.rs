//! Admin templates: built into the binary, our own markup and styles.

use minijinja::{Environment, Value};

use crate::error::AdminError;

/// Admin templates: name → source.
const TEMPLATES: &[(&str, &str)] = &[
    ("layout.html", include_str!("../templates/layout.html")),
    ("login.html", include_str!("../templates/login.html")),
    ("desktop.html", include_str!("../templates/desktop.html")),
    ("list.html", include_str!("../templates/list.html")),
    ("form.html", include_str!("../templates/form.html")),
    ("message.html", include_str!("../templates/message.html")),
    ("fields.html", include_str!("../templates/fields.html")),
];

/// Admin styles.
pub const CSS: &str = include_str!("../templates/admin.css");
/// A small script: select all rows, confirm actions, tabs.
pub const JS: &str = include_str!("../templates/admin.js");

pub fn environment() -> Result<Environment<'static>, AdminError> {
    let mut env = Environment::new();
    for (name, source) in TEMPLATES {
        env.add_template(name, source)?;
    }
    Ok(env)
}

pub fn render(env: &Environment<'static>, name: &str, ctx: Value) -> Result<String, AdminError> {
    Ok(env.get_template(name)?.render(ctx)?)
}
