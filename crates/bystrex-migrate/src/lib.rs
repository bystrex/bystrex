//! `bystrex migrate template`: translating Bitrix component templates (`template.php`)
//! into Bystrex Jinja templates. What is not translated is marked `{# MIGRATE: … #}`
//! and goes into the notes for `MIGRATION.md`. The [`plugin`] module parses the site's
//! PHP (`init.php`) and writes a draft JS plugin. PHP is never executed.

pub mod ast;
mod calls;
pub mod component_draft;
mod component_files;
mod cond;
pub mod dir;
pub mod emit;
mod expr;
pub mod lang;
pub mod lex;
pub mod page;
pub mod parse;
pub mod plugin;
pub mod plugin_api;
pub mod plugin_draft;
pub mod site_calls;
pub mod site_template;
pub mod value;

pub use component_files::COMPLEX_PAGES;
pub use dir::{convert_dir, ConvertError, Report};
pub use emit::Note;
pub use lex::LexError;
pub use page::{page, Page};
pub use site_template::{convert_site_template, merge_site_template};

/// A Jinja template and notes on what was not translated.
#[derive(Debug, Clone)]
pub struct Converted {
    pub jinja: String,
    pub notes: Vec<Note>,
}

/// Translates the text of `template.php`.
pub fn template(src: &str) -> Result<Converted, LexError> {
    let tree = parse::parse(src)?;
    let mut emitter = emit::Emitter::new();
    emitter.block(&tree);
    let (jinja, notes) = emitter.finish();
    Ok(Converted { jinja, notes })
}

#[cfg(test)]
mod tests;
