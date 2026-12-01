//! Files of a component template folder. A complex component template has
//! pages `news.php`, `detail.php`… instead of `template.php`: each becomes
//! `<page>.html`, and the pages' phrases go to a shared `lang/<language>.toml`.
//! Nested templates of simple components `bitrix/<component>/<template>/`
//! move to `bx/<block>/<template>/`: that is where the block called from
//! a complex component page looks for them.

use std::fs;
use std::path::{Path, PathBuf};

use crate::dir::{io, ConvertError, Job};

/// Pages by which a folder is recognized as a complex component template.
pub const COMPLEX_PAGES: &[&str] = &[
    "news.php",
    "section.php",
    "detail.php",
    "sections.php",
    "element.php",
];

/// Page name of a complex template: `detail.php` → `detail`.
fn page_name(file: &str) -> Option<&str> {
    let stem = file.strip_suffix(".php")?;
    let ok = !stem.is_empty()
        && stem.len() <= 64
        && stem.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !matches!(stem, "template" | "result_modifier" | "component_epilog");
    ok.then_some(stem)
}

fn lang_name(lang: &str) -> bool {
    (1..=8).contains(&lang.len()) && lang.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Whether the folder has complex template pages (and no `template.php`).
pub(crate) fn is_complex(src: &Path) -> bool {
    !src.join("template.php").is_file() && COMPLEX_PAGES.iter().any(|p| src.join(p).is_file())
}

impl Job<'_> {
    /// Template file `parts` that goes into `prefix` of the destination folder.
    pub(crate) fn template_file(
        &mut self,
        path: &Path,
        parts: &[&str],
        rel_s: &str,
        prefix: &Path,
    ) -> Result<(), ConvertError> {
        let root = prefix.as_os_str().is_empty();
        match parts {
            ["template.php"] => self.jinja(path, rel_s, &prefix.join("template.html"))?,
            [file] if root && self.complex && page_name(file).is_some() => {
                let name = page_name(file).unwrap_or_default();
                self.jinja(path, rel_s, &prefix.join(format!("{name}.html")))?;
            }
            ["lang", lang, file]
                if lang_name(lang)
                    && (*file == "template.php"
                        || (root && self.complex && page_name(file).is_some())) =>
            {
                self.lang(
                    path,
                    rel_s,
                    prefix.join("lang").join(format!("{lang}.toml")),
                )?;
            }
            ["bitrix", comp, tpl, rest @ ..] if root && self.complex && !rest.is_empty() => {
                let block = bystrex_core::core_blocks::resolve(comp);
                match block.and_then(|b| bystrex_core::layout::component_folder(b, tpl).map(|_| b))
                {
                    Some(block) => {
                        let nested = Path::new("bx").join(block).join(tpl);
                        self.template_file(path, rest, rel_s, &nested)?;
                    }
                    None if block.is_none() => self.report.note(
                        rel_s,
                        0,
                        "the component is not in the Bystrex core: the template is not migrated",
                    ),
                    None => self
                        .report
                        .note(rel_s, 0, "invalid template name, not migrated"),
                }
            }
            ["result_modifier.php"] => self.modifier(path, rel_s, prefix)?,
            // Parameter captions are not needed: the block schema describes parameters.
            ["lang", ..] | [".parameters.php"] | [".description.php"] => {}
            _ if rel_s.ends_with(".php") => {
                self.report.note(
                    rel_s,
                    0,
                    "PHP is not migrated automatically: port the logic to a plugin",
                );
            }
            _ => {
                let bytes = fs::read(path).map_err(io(path))?;
                let rel: PathBuf = parts.iter().collect();
                self.write(&prefix.join(rel), &bytes)?;
            }
        }
        Ok(())
    }

    /// PHP template → Jinja in `target`.
    fn jinja(&mut self, path: &Path, rel_s: &str, target: &Path) -> Result<(), ConvertError> {
        let Some(src) = self.read_text(path, rel_s)? else {
            return Ok(());
        };
        match crate::template(&src) {
            Ok(done) => {
                for note in done.notes {
                    self.report.note(rel_s, note.line, note.text);
                }
                self.write(target, done.jinja.as_bytes())?;
            }
            Err(e) => self.report.note(rel_s, e.line, e.message),
        }
        Ok(())
    }

    /// Phrases accumulate per destination file: complex component pages share one file.
    fn lang(&mut self, path: &Path, rel_s: &str, target: PathBuf) -> Result<(), ConvertError> {
        let Some(src) = self.read_text(path, rel_s)? else {
            return Ok(());
        };
        match crate::lang::messages(&src) {
            Ok((table, notes)) => {
                for note in notes {
                    self.report.note(rel_s, note.line, note.text);
                }
                self.langs.entry(target).or_default().extend(table);
            }
            Err(e) => self.report.note(rel_s, e.line, e.message),
        }
        Ok(())
    }

    /// Accumulated phrases go to disk.
    pub(crate) fn write_langs(&mut self) -> Result<(), ConvertError> {
        for (target, table) in std::mem::take(&mut self.langs) {
            let text = toml::to_string(&table).unwrap_or_default();
            self.write(&target, text.as_bytes())?;
        }
        Ok(())
    }

    /// `result_modifier.php` → draft `result_modifier.js` with PHP in comments.
    fn modifier(&mut self, path: &Path, rel_s: &str, prefix: &Path) -> Result<(), ConvertError> {
        let Some(src) = self.read_text(path, rel_s)? else {
            return Ok(());
        };
        match crate::plugin::analyze(&src) {
            Ok(analysis) => {
                let js = crate::component_draft::modifier(rel_s, &src, &analysis);
                self.write(&prefix.join("result_modifier.js"), js.as_bytes())?;
                self.report.note(
                    rel_s,
                    0,
                    "result_modifier.js draft: rewrite the PHP from the `//|` lines in JS",
                );
            }
            Err(e) => self.report.note(rel_s, 0, format!("not parsed: {e}")),
        }
        Ok(())
    }
}
