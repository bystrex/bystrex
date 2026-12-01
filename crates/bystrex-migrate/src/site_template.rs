//! Site template folder of 1C-Bitrix → Bystrex template folder:
//! `header.php` + `footer.php` → a single
//! `layout.html`, with the page content as `{% block content %}` between them;
//! `lang/<language>/header.php` and `footer.php` → `lang/<language>.toml`; styles,
//! scripts and images as is. Component templates (`components/`)
//! are migrated separately, as component templates. Include areas of the template
//! folder (`include_areas/phone.php`) are translated like pages into
//! `include_areas/phone.html`, where the `bx:main.include` block finds them.

use std::collections::BTreeMap;
use std::path::Path;

use crate::dir::{ConvertError, Job, Report};
use crate::emit::Emitter;
use crate::lex::LexError;
use crate::Converted;

/// What `ShowHead()` includes from the site template folder, in order.
const HEAD_CSS: &[&str] = &["styles.css", "template_styles.css"];
/// Site template header and footer.
const FRAME: &[&str] = &["header.php", "footer.php"];
use bystrex_core::areas::TEMPLATE_AREA_DIRS as AREA_DIRS;

/// Site template phrases per language, collected from the header and footer.
#[derive(Debug, Default)]
pub(crate) struct Site {
    langs: BTreeMap<String, toml::Table>,
}

/// Part of a site template (`header.php` or `footer.php`) → Jinja.
/// `css` are the template folder styles for `ShowHead()`.
pub fn layout_part(src: &str, css: &[String]) -> Result<Converted, LexError> {
    let tree = crate::parse::parse(src)?;
    let mut emitter = Emitter::new().with_head_css(css.to_vec());
    emitter.block(&tree);
    let (jinja, notes) = emitter.finish();
    Ok(Converted { jinja, notes })
}

/// A regular file, not a file system link.
fn plain_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

impl Job<'_> {
    /// Files that mean something different in a site template than in a component template.
    /// `true` means the file was handled here.
    pub(crate) fn site_file(
        &mut self,
        path: &Path,
        parts: &[&str],
        rel: &str,
    ) -> Result<bool, ConvertError> {
        match parts {
            [file] if FRAME.contains(file) => {}
            ["components", ..] | ["description.php"] | [".styles.php"] => {}
            ["lang", lang, file] if FRAME.contains(file) => self.site_lang(path, lang, rel)?,
            ["lang", ..] => {}
            [dir, _, ..] if AREA_DIRS.contains(dir) && rel.ends_with(".php") => {
                self.site_area(path, rel)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// A site template include area → Jinja next to it, with the `.html` extension.
    fn site_area(&mut self, path: &Path, rel: &str) -> Result<(), ConvertError> {
        let Some(target) = bystrex_core::areas::rel(rel) else {
            self.report
                .note(rel, 0, "invalid file name, the area is not migrated");
            return Ok(());
        };
        let Some(src) = self.read_text(path, rel)? else {
            return Ok(());
        };
        match crate::page(&src) {
            Ok(done) => {
                for note in done.notes {
                    self.report.note(rel, note.line, note.text);
                }
                self.write(Path::new(&target), done.jinja.as_bytes())?;
            }
            Err(e) => self.report.note(rel, e.line, e.message),
        }
        Ok(())
    }

    fn site_lang(&mut self, path: &Path, lang: &str, rel: &str) -> Result<(), ConvertError> {
        let valid =
            (1..=8).contains(&lang.len()) && lang.chars().all(|c| c.is_ascii_alphanumeric());
        if !valid {
            self.report.note(
                rel,
                0,
                "invalid language name, the phrases are not migrated",
            );
            return Ok(());
        }
        let Some(src) = self.read_text(path, rel)? else {
            return Ok(());
        };
        match crate::lang::messages(&src) {
            Ok((table, notes)) => {
                for note in notes {
                    self.report.note(rel, note.line, note.text);
                }
                if let Some(site) = self.site.as_mut() {
                    site.langs.entry(lang.to_owned()).or_default().extend(table);
                }
            }
            Err(e) => self.report.note(rel, e.line, e.message),
        }
        Ok(())
    }

    fn site_layout(&mut self) -> Result<(), ConvertError> {
        let css: Vec<String> = HEAD_CSS
            .iter()
            .filter(|f| plain_file(&self.src.join(f)))
            .map(|f| (*f).to_owned())
            .collect();
        let mut jinja = String::new();
        for file in FRAME {
            let path = self.src.join(file);
            if !plain_file(&path) {
                self.report
                    .note(file, 0, "no file: part of the site template is empty");
                if *file == "header.php" {
                    jinja.push_str("{% block content %}{% endblock %}\n");
                }
                continue;
            }
            let Some(src) = self.read_text(&path, file)? else {
                return Ok(());
            };
            match layout_part(&src, &css) {
                Ok(done) => {
                    for note in done.notes {
                        self.report.note(file, note.line, note.text);
                    }
                    jinja.push_str(&done.jinja);
                }
                Err(e) => {
                    self.report.note(file, e.line, e.message);
                    return Ok(());
                }
            }
            if *file == "header.php" {
                jinja.push_str("\n{% block content %}{% endblock %}\n");
            }
        }
        self.write(Path::new("layout.html"), jinja.as_bytes())
    }
}

/// Migrates the site template folder `src` (with `header.php`) to `dst`.
pub fn convert_site_template(
    src: &Path,
    dst: &Path,
    overwrite: bool,
) -> Result<Report, ConvertError> {
    run(src, dst, overwrite, None)
}

/// Migrates a site template into an existing folder `dst`: a file already there
/// is replaced only if `replace(path from dst)`, otherwise it stays and
/// goes into `Report::kept`.
pub fn merge_site_template(
    src: &Path,
    dst: &Path,
    replace: &dyn Fn(&Path) -> bool,
) -> Result<Report, ConvertError> {
    run(src, dst, false, Some(replace))
}

fn run(
    src: &Path,
    dst: &Path,
    overwrite: bool,
    replace: Option<&dyn Fn(&Path) -> bool>,
) -> Result<Report, ConvertError> {
    if !plain_file(&src.join("header.php")) {
        return Err(ConvertError::NotSiteTemplate(src.to_owned()));
    }
    let mut job = Job {
        src,
        dst,
        overwrite,
        report: Report::default(),
        site: Some(Site::default()),
        replace,
        complex: false,
        langs: BTreeMap::new(),
    };
    job.walk(Path::new(""), 0)?;
    job.site_layout()?;
    let langs = job.site.take().map(|s| s.langs).unwrap_or_default();
    for (lang, table) in langs {
        let text = toml::to_string(&table).unwrap_or_default();
        job.write(
            &Path::new("lang").join(format!("{lang}.toml")),
            text.as_bytes(),
        )?;
    }
    Ok(job.report)
}
