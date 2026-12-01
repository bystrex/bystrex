//! Writing project files the core creates: `schema/<code>.auto.toml`
//! and pages from the import. Files written by a human are not overwritten.

use std::path::{Path, PathBuf};

use crate::error::CoreError;
use crate::migrate::PageRecord;
use crate::schema::{IblockHeader, PropertySchema, ReferenceSchema};
use crate::schema_file::SchemaFile;

fn io(path: &Path, source: std::io::Error) -> CoreError {
    CoreError::io(path, source)
}

fn invalid(file: String, message: String) -> CoreError {
    CoreError::Invalid { file, message }
}

/// Writes `schema/<code>.auto.toml`. If there is no manual file `schema/<code>.toml`,
/// the `[iblock]` header also goes into the auto file; if there is, only properties
/// missing from the manual file. Previous properties of the auto file are kept.
pub fn write_auto_schema(
    root: &Path,
    header: &IblockHeader,
    properties: &[PropertySchema],
) -> Result<PathBuf, CoreError> {
    if !crate::schema::is_code(&header.code) {
        return Err(invalid(
            format!("schema/{}.auto.toml", header.code),
            "the infoblock code must consist of ASCII letters, digits and _".to_owned(),
        ));
    }
    let dir = root.join("schema");
    let manual_path = dir.join(format!("{}.toml", header.code));
    let auto_path = dir.join(format!("{}.auto.toml", header.code));
    let read = |path: &Path| {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| SchemaFile::parse(&text).ok())
    };
    let manual = read(&manual_path);
    let mut file = read(&auto_path).unwrap_or_default();
    if file.reference.is_some() || manual.as_ref().is_some_and(|m| m.reference.is_some()) {
        return Err(invalid(
            format!("schema/{}.auto.toml", header.code),
            "the code is already taken by a reference table".to_owned(),
        ));
    }

    let manual_has_header = manual.as_ref().is_some_and(|m| m.iblock.is_some());
    file.iblock = (!manual_has_header).then(|| header.clone());
    let in_manual = |code: &str| {
        manual
            .as_ref()
            .is_some_and(|m| m.properties.iter().any(|p| p.code == code))
    };
    for property in properties {
        match file.properties.iter_mut().find(|p| p.code == property.code) {
            Some(slot) => *slot = property.clone(),
            None => file.properties.push(property.clone()),
        }
    }
    file.properties.retain(|p| !in_manual(&p.code));

    let text = file
        .to_auto_toml()
        .map_err(|e| invalid(format!("schema/{}.auto.toml", header.code), e.to_string()))?;
    std::fs::create_dir_all(&dir).map_err(|e| io(&dir, e))?;
    std::fs::write(&auto_path, text).map_err(|e| io(&auto_path, e))?;
    Ok(auto_path)
}

/// Writes a reference table to `schema/<code>.auto.toml`: `[reference]` and the
/// `[[property]]` fields missing from the manual file. An infoblock code is not taken over.
pub fn write_auto_reference(
    root: &Path,
    reference: &ReferenceSchema,
) -> Result<PathBuf, CoreError> {
    let code = &reference.code;
    let name = format!("schema/{code}.auto.toml");
    if !crate::schema::is_code(code) {
        return Err(invalid(
            name,
            "reference table code: ASCII letters, digits and _".to_owned(),
        ));
    }
    let dir = root.join("schema");
    let read = |path: &Path| {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| SchemaFile::parse(&text).ok())
    };
    let manual = read(&dir.join(format!("{code}.toml")));
    let auto_path = dir.join(format!("{code}.auto.toml"));
    let old = read(&auto_path).unwrap_or_default();
    if old.iblock.is_some() || manual.as_ref().is_some_and(|m| m.iblock.is_some()) {
        return Err(invalid(
            name,
            "the code is already taken by an infoblock".to_owned(),
        ));
    }
    let in_manual = |c: &str| {
        manual
            .as_ref()
            .is_some_and(|m| m.properties.iter().any(|p| p.code == c))
    };
    let manual_has_header = manual.as_ref().is_some_and(|m| m.reference.is_some());
    let file = SchemaFile {
        reference: (!manual_has_header).then(|| reference.clone()),
        properties: reference
            .properties
            .iter()
            .filter(|p| !in_manual(&p.code))
            .cloned()
            .collect(),
        ..SchemaFile::default()
    };
    let text = file
        .to_auto_toml()
        .map_err(|e| invalid(name, e.to_string()))?;
    std::fs::create_dir_all(&dir).map_err(|e| io(&dir, e))?;
    std::fs::write(&auto_path, text).map_err(|e| io(&auto_path, e))?;
    Ok(auto_path)
}

/// Page path `/about/team/` → `about/team`; the root → `index`.
/// Rejects paths that would lead the write outside `pages/`.
fn page_stem(path: &str) -> Option<String> {
    let trimmed = path.trim_matches('/');
    if trimmed.is_empty() {
        return Some("index".to_owned());
    }
    let ok = trimmed.split('/').all(|segment| {
        !segment.is_empty()
            && segment != "."
            && segment != ".."
            && !segment.contains(['\\', '\0', ':'])
    });
    ok.then(|| trimmed.to_owned())
}

fn one_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Exported HTML as template text: `{{`, `{%`, `{#` do not become tags,
/// otherwise the previous site's content would be executed by the new site's template engine.
pub fn inert(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut chars = html.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '{' && matches!(chars.peek(), Some('{' | '%' | '#')) {
            out.push_str("{{ \"{\" }}");
        } else {
            out.push(c);
        }
    }
    out
}

/// Writes a page from the import to `pages/`. Returns `None` if a page
/// with this address already exists (it is left alone). `template` is the body already
/// translated into a template; without it, the record's `html` is output as is.
pub fn write_page(
    root: &Path,
    page: &PageRecord,
    template: Option<&str>,
) -> Result<Option<PathBuf>, CoreError> {
    let stem = page_stem(&page.path)
        .ok_or_else(|| invalid(page.path.clone(), "invalid page path".to_owned()))?;
    let pages = root.join("pages");
    let candidates = [
        format!("{stem}.html"),
        format!("{stem}.md"),
        format!("{stem}/index.html"),
        format!("{stem}/index.md"),
    ];
    if candidates.iter().any(|c| pages.join(c).exists()) {
        return Ok(None);
    }
    let target = pages.join(&candidates[0]);

    let mut properties = crate::page_dirs::normalize(page.properties.clone())
        .map_err(|e| invalid(page.path.clone(), e))?;
    // `title` and `description` are page fields: the property goes into the field if it is empty.
    let title = page.title.clone().or_else(|| properties.remove("title"));
    let description = page
        .description
        .clone()
        .or_else(|| properties.remove("description"));
    properties.retain(|k, _| k != "title" && k != "description");
    let line = |v: Option<String>| v.map(|v| one_line(&v)).filter(|v| !v.is_empty());
    let body = match template {
        Some(body) => body.to_owned(),
        None => inert(&page.html),
    };
    let text = crate::pages::compose(&crate::pages::Page {
        url: page.path.clone(),
        file: String::new(),
        format: crate::pages::PageFormat::Html,
        title: line(title),
        description: line(description),
        legacy_path: line(page.legacy_path.clone()),
        layout: None,
        properties,
        body,
        body_line_offset: 0,
    });

    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
    }
    std::fs::write(&target, text).map_err(|e| io(&target, e))?;
    Ok(Some(target))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages;

    fn record(path: &str) -> PageRecord {
        PageRecord {
            path: path.to_owned(),
            title: Some("About the company".to_owned()),
            description: None,
            legacy_path: Some("/about/index.php".to_owned()),
            html: "<h1>About the company</h1>\n".to_owned(),
            php: None,
            properties: Default::default(),
        }
    }

    #[test]
    fn page_is_written_once_and_parses_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_page(dir.path(), &record("/about/"), None)
            .unwrap()
            .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let (page, problems) = pages::parse("about.html", &text).unwrap();
        assert!(problems.is_empty());
        assert_eq!(page.url, "/about/");
        assert_eq!(page.legacy_path.as_deref(), Some("/about/index.php"));
        assert_eq!(page.body, "<h1>About the company</h1>\n");
        // A repeated import does not overwrite a human's edits.
        assert!(write_page(dir.path(), &record("/about/"), None)
            .unwrap()
            .is_none());
    }

    #[test]
    fn page_path_cannot_escape_pages_dir() {
        let dir = tempfile::tempdir().unwrap();
        assert!(write_page(dir.path(), &record("/../secret/"), None).is_err());
        assert!(write_page(dir.path(), &record("/a//b/"), None).is_err());
        assert_eq!(page_stem("/").as_deref(), Some("index"));
    }

    #[test]
    fn imported_html_never_becomes_template_tags() {
        assert_eq!(
            inert("<p>{{ 7*7 }} {% x %} {# c #} { a }</p>"),
            "<p>{{ \"{\" }}{ 7*7 }} {{ \"{\" }}% x %} {{ \"{\" }}# c #} { a }</p>"
        );
        assert_eq!(inert("{{{"), "{{ \"{\" }}{{ \"{\" }}{");
    }

    #[test]
    fn auto_schema_respects_manual_file() {
        let dir = tempfile::tempdir().unwrap();
        let schema = dir.path().join("schema");
        std::fs::create_dir_all(&schema).unwrap();
        let parsed = SchemaFile::parse(
            "[iblock]\ncode='news'\nname='News'\n\n[[property]]\ncode='SOURCE'\nname='Source'\ntype='string'\n\n[[property]]\ncode='TAGS'\nname='Tags'\ntype='string'\n",
        )
        .unwrap();
        let header = parsed.iblock.clone().unwrap();

        // A code with path separators cannot become a file name.
        let mut evil = header.clone();
        evil.code = "../evil".to_owned();
        assert!(write_auto_schema(dir.path(), &evil, &[]).is_err());

        // There is no manual file: the header goes into the auto file.
        let path = write_auto_schema(dir.path(), &header, &parsed.properties).unwrap();
        let auto = SchemaFile::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(auto.iblock.is_some());
        assert_eq!(auto.properties.len(), 2);

        // The manual file describes the header and SOURCE: only TAGS remains in auto.
        std::fs::write(
            schema.join("news.toml"),
            "[iblock]\ncode='news'\nname='News'\n\n[[property]]\ncode='SOURCE'\nname='Source'\ntype='string'\n",
        )
        .unwrap();
        write_auto_schema(dir.path(), &header, &parsed.properties).unwrap();
        let auto = SchemaFile::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(auto.iblock.is_none());
        assert_eq!(auto.properties.len(), 1);
        assert_eq!(auto.properties[0].code, "TAGS");
    }
}
