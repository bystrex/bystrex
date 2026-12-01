//! Loading a site project from disk: `bystrex.toml`, `schema/`, `menu/`, `pages/`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::diag::{line_of_offset, Diagnostic};
use crate::error::CoreError;
use crate::iblock_types::{self, IblockType};
use crate::layout;
use crate::menu::Menu;
use crate::package::{self, Package};
use crate::pages::{self, Page};
use crate::schema::{IblockSchema, PropertySchema, ReferenceSchema};
use crate::schema_file::{split_name, SchemaFile};

/// Site structure read from files. The database is not part of it.
#[derive(Debug, Clone, Default)]
pub struct Project {
    pub root: PathBuf,
    pub config: Config,
    pub iblocks: Vec<IblockSchema>,
    /// Infoblock types from `settings/iblock_types.toml`; implicit ones via `iblock_types::all`.
    pub iblock_types: Vec<IblockType>,
    pub references: Vec<ReferenceSchema>,
    pub menus: BTreeMap<String, Menu>,
    /// Web forms `forms/<code>.toml`.
    pub forms: BTreeMap<String, crate::forms::FormDef>,
    pub pages: Vec<Page>,
    /// Page sections `pages/**/_section.toml` by folder address.
    pub sections: crate::page_dirs::Sections,
    /// Third-party modules `local/modules/<vendor>.<module>/`, including disabled ones.
    pub packages: Vec<Package>,
}

impl Project {
    /// Loads the project; any error in the files is a refusal.
    pub fn load(root: &Path) -> Result<Self, CoreError> {
        let (project, diagnostics) = Self::load_lenient(root);
        let errors: Vec<&Diagnostic> = diagnostics.iter().filter(|d| d.is_error()).collect();
        match errors.first() {
            None => Ok(project),
            Some(first) => Err(CoreError::Project {
                count: errors.len(),
                first: first.to_string(),
            }),
        }
    }

    /// Loads everything that could be parsed and a list of findings, for `bystrex check`
    /// and dev mode, where the server must not crash because of an error in a file.
    pub fn load_lenient(root: &Path) -> (Self, Vec<Diagnostic>) {
        let mut diags = Vec::new();
        let mut project = Project {
            root: root.to_path_buf(),
            ..Project::default()
        };
        project.config = load_config(root, &mut diags);
        load_schema(root, &root.join("schema"), None, &mut project, &mut diags);
        project.iblock_types = iblock_types::load(root, &mut diags);
        project.packages = package::load(root, &project.config, &mut diags);
        for package in project.packages.clone().iter().filter(|p| p.enabled) {
            let prefix = package.code_prefix();
            let dir = package.dir.join(package::SCHEMA_DIR);
            load_schema(root, &dir, Some(&prefix), &mut project, &mut diags);
        }
        for schema in &project.iblocks {
            for id in &schema.header.sites {
                if project.config.site_by_id(id).is_none() {
                    diags.push(Diagnostic::error(
                        "BX202",
                        schema.file.clone(),
                        format!(
                            "site \"{id}\" is not described in bystrex.toml ([[site]] with id = \"{id}\")"
                        ),
                    ));
                }
            }
        }
        load_menus(root, &mut project, &mut diags);
        project.forms = crate::forms::load(root, &mut diags);
        project.pages = pages::load(root, &mut diags);
        project.sections = crate::page_dirs::load(root, &mut diags);
        (project, diags)
    }

    pub fn iblock(&self, code: &str) -> Option<&IblockSchema> {
        self.iblocks.iter().find(|i| i.code() == code)
    }

    /// All infoblock types: declared and implicit.
    pub fn all_iblock_types(&self) -> Vec<IblockType> {
        iblock_types::all(&self.iblock_types, &self.iblocks)
    }

    /// Default site template folder: `local/templates/<template>/`.
    pub fn template_dir(&self) -> PathBuf {
        self.template_dir_of(self.config.site().template())
    }
    /// The same folder from the project root, for messages: `local/templates/main`.
    pub fn template_rel(&self) -> String {
        layout::template_dir(self.config.site().template())
    }
    /// `SITE_TEMPLATE_PATH`: the template folder address on the site.
    pub fn template_path(&self) -> String {
        layout::template_path(self.config.site().template())
    }
    /// Template folder by name.
    pub fn template_dir_of(&self, template: &str) -> PathBuf {
        self.root.join(layout::template_dir(template))
    }
    /// Site code: `local/php_interface/`.
    pub fn php_interface_dir(&self) -> PathBuf {
        self.root.join(layout::PHP_INTERFACE)
    }
    pub fn schema_dir(&self) -> PathBuf {
        self.root.join("schema")
    }
    pub fn pages_dir(&self) -> PathBuf {
        self.root.join("pages")
    }
    pub fn data_dir(&self) -> PathBuf {
        self.root.join("data")
    }
    pub fn db_path(&self) -> PathBuf {
        self.data_dir().join("bystrex.db")
    }
    pub fn upload_dir(&self) -> PathBuf {
        self.data_dir().join("upload")
    }
}

pub(crate) fn toml_diag(
    code: &'static str,
    file: &str,
    text: &str,
    e: &toml::de::Error,
) -> Diagnostic {
    let line = e.span().map(|s| line_of_offset(text, s.start));
    Diagnostic::error(code, file, e.message().to_owned()).at_line(line)
}

fn load_config(root: &Path, diags: &mut Vec<Diagnostic>) -> Config {
    let file = "bystrex.toml";
    let text = match std::fs::read_to_string(root.join(file)) {
        Ok(text) => text,
        Err(e) => {
            diags.push(
                Diagnostic::error("BX101", file, format!("the file cannot be read: {e}"))
                    .with_hint("create a site with `bystrex init <directory>`"),
            );
            return Config::default();
        }
    };
    match Config::parse(&text) {
        Ok(config) => {
            for problem in config.problems() {
                diags.push(Diagnostic::error("BX103", file, problem));
            }
            config
        }
        Err(e) => {
            diags.push(toml_diag("BX102", file, &text, &e));
            Config::default()
        }
    }
}

/// Directory files with the given extension, sorted by name.
pub(crate) fn list_files(dir: &Path, extensions: &[&str]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| extensions.contains(&e))
            {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

/// Path relative to the directory, with `/` as the separator.
pub(crate) fn rel(path: &Path, base: &Path) -> String {
    path.strip_prefix(base)
        .unwrap_or(path)
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Schema files of directory `dir`. In a plugin package (`prefix`) codes start with the
/// package prefix and do not clash with site codes.
fn load_schema(
    root: &Path,
    dir: &Path,
    prefix: Option<&str>,
    project: &mut Project,
    diags: &mut Vec<Diagnostic>,
) {
    let dir = dir.to_path_buf();
    // code → (manual file, auto file)
    let mut groups: BTreeMap<String, [Option<(String, SchemaFile)>; 2]> = BTreeMap::new();
    for path in list_files(&dir, &["toml"]) {
        let file = rel(&path, root);
        let name = rel(&path, &dir);
        let Some((code, auto)) = split_name(&name) else {
            continue;
        };
        if let Some(prefix) = prefix {
            if !code.starts_with(prefix) {
                diags.push(Diagnostic::error(
                    "BX805",
                    file,
                    format!("module schema code \"{code}\" must start with {prefix}"),
                ));
                continue;
            }
            let taken =
                project.iblock(code).is_some() || project.references.iter().any(|r| r.code == code);
            if taken {
                diags.push(Diagnostic::error(
                    "BX805",
                    file,
                    format!("code \"{code}\" is already taken by the site schema"),
                ));
                continue;
            }
        }
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => {
                diags.push(Diagnostic::error(
                    "BX201",
                    file,
                    format!("the file cannot be read: {e}"),
                ));
                continue;
            }
        };
        match SchemaFile::parse(&text) {
            Ok(parsed) => {
                groups.entry(code.to_owned()).or_default()[usize::from(auto)] =
                    Some((file, parsed));
            }
            Err(e) => diags.push(toml_diag("BX201", &file, &text, &e)),
        }
    }

    let mut pending = Vec::new();
    for (code, [manual, auto]) in groups {
        let first_file = manual
            .as_ref()
            .or(auto.as_ref())
            .map(|(f, _)| f.clone())
            .unwrap_or_default();
        let reference = manual
            .as_ref()
            .and_then(|(_, s)| s.reference.clone())
            .or_else(|| auto.as_ref().and_then(|(_, s)| s.reference.clone()));
        if let Some(mut reference) = reference {
            if reference.code != code {
                diags.push(name_mismatch(&first_file, &reference.code, &code));
            }
            reference.properties = merged(
                manual.as_ref().map(|(_, s)| &s.properties),
                auto.as_ref().map(|(_, s)| &s.properties),
            );
            project.references.push(reference);
            continue;
        }
        let header = manual
            .as_ref()
            .and_then(|(f, s)| s.iblock.clone().map(|h| (f.clone(), h)))
            .or_else(|| {
                auto.as_ref()
                    .and_then(|(f, s)| s.iblock.clone().map(|h| (f.clone(), h)))
            });
        let Some((file, header)) = header else {
            diags.push(
                Diagnostic::error("BX202", first_file, "the file has no [iblock] table")
                    .with_hint("add [iblock] with keys code and name"),
            );
            continue;
        };
        if header.code != code {
            diags.push(name_mismatch(&file, &header.code, &code));
        }
        let landings = manual
            .as_ref()
            .map(|(_, s)| s.landings.clone())
            .unwrap_or_default();
        let mut properties = manual.map(|(_, s)| s.properties).unwrap_or_default();
        for property in auto.map(|(_, s)| s.properties).unwrap_or_default() {
            if !properties.iter().any(|p| p.code == property.code) {
                properties.push(property);
            }
        }
        pending.push(IblockSchema {
            header,
            properties,
            landings,
            file,
        });
    }

    let references: Vec<String> = project.references.iter().map(|r| r.code.clone()).collect();
    for iblock in pending {
        let same_id = iblock.header.id.and_then(|id| {
            project
                .iblocks
                .iter()
                .find(|other| other.header.id == Some(id))
        });
        if let Some(other) = same_id {
            diags.push(Diagnostic::error(
                "BX202",
                iblock.file.clone(),
                format!(
                    "the infoblock id is already taken by infoblock \"{}\"",
                    other.code()
                ),
            ));
        }
        for problem in iblock.problems(&references) {
            diags.push(Diagnostic::error("BX202", iblock.file.clone(), problem));
        }
        for warning in iblock.warnings() {
            diags.push(Diagnostic::warning("BX204", iblock.file.clone(), warning));
        }
        project.iblocks.push(iblock);
    }
}

/// Properties of the manual file, then those from `.auto` missing in the manual one.
fn merged(
    manual: Option<&Vec<PropertySchema>>,
    auto: Option<&Vec<PropertySchema>>,
) -> Vec<PropertySchema> {
    let mut out = manual.cloned().unwrap_or_default();
    for property in auto.into_iter().flatten() {
        if !out.iter().any(|p| p.code == property.code) {
            out.push(property.clone());
        }
    }
    out
}

fn name_mismatch(file: &str, code: &str, expected: &str) -> Diagnostic {
    Diagnostic::error(
        "BX203",
        file,
        format!("code = \"{code}\" does not match the file name \"{expected}\""),
    )
    .with_hint("the schema file name must match the code: schema/<code>.toml")
}

fn load_menus(root: &Path, project: &mut Project, diags: &mut Vec<Diagnostic>) {
    let dir = root.join("menu");
    for path in list_files(&dir, &["toml"]) {
        let file = rel(&path, root);
        let name = rel(&path, &dir);
        let name = name.strip_suffix(".toml").unwrap_or(&name).to_owned();
        match std::fs::read_to_string(&path) {
            Ok(text) => match Menu::parse(&text) {
                Ok(menu) => {
                    project.menus.insert(name, menu);
                }
                Err(e) => diags.push(toml_diag("BX301", &file, &text, &e)),
            },
            Err(e) => diags.push(Diagnostic::error(
                "BX301",
                file,
                format!("the file cannot be read: {e}"),
            )),
        }
    }
}
