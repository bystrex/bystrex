//! `bystrex module`: installing third-party modules into `local/modules/`.
//! Installed versions and checksums are in `modules.lock`, so a manual
//! edit of a module on the server shows up in `bystrex module list`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{bail, Context};
use bystrex_core::layout::MODULES;
use bystrex_core::package::{self, ModuleFile, Package};
use bystrex_core::Project;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::commands::require_project;

pub const LOCK_FILE: &str = "modules.lock";

#[derive(Debug, Default, Serialize, Deserialize)]
struct Lock {
    #[serde(default)]
    module: Vec<Locked>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Locked {
    id: String,
    version: String,
    sha256: String,
}

fn read_lock(root: &Path) -> anyhow::Result<Lock> {
    let path = root.join(LOCK_FILE);
    if !path.is_file() {
        return Ok(Lock::default());
    }
    let text = std::fs::read_to_string(&path)?;
    toml::from_str(&text).with_context(|| format!("{LOCK_FILE} not parsed"))
}

fn write_lock(root: &Path, lock: &mut Lock) -> anyhow::Result<()> {
    lock.module.sort_by(|a, b| a.id.cmp(&b.id));
    let text = format!(
        "# Written by `bystrex module`: installed modules and their checksums.\n{}",
        toml::to_string(lock)?
    );
    std::fs::write(root.join(LOCK_FILE), text)?;
    Ok(())
}

/// Module files in order, without service folders like `.git`.
fn files(dir: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(path) = stack.pop() {
        for entry in std::fs::read_dir(&path)? {
            let entry = entry?;
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let kind = entry.file_type()?;
            if kind.is_dir() {
                stack.push(entry.path());
            } else if kind.is_file() {
                out.push(entry.path().strip_prefix(dir)?.to_path_buf());
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Checksum: paths and contents of all module files.
fn checksum(dir: &Path) -> anyhow::Result<String> {
    let mut hash = Sha256::new();
    for rel in files(dir)? {
        hash.update(rel.to_string_lossy().replace('\\', "/").as_bytes());
        hash.update([0]);
        hash.update(std::fs::read(dir.join(&rel))?);
        hash.update([0]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn copy(from: &Path, to: &Path) -> anyhow::Result<()> {
    for rel in files(from)? {
        let target = to.join(&rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(from.join(&rel), &target)
            .with_context(|| format!("not copied {}", rel.display()))?;
    }
    Ok(())
}

/// Module id from the source's `install/module.toml`.
fn source_id(source: &Path) -> anyhow::Result<String> {
    let path = source.join(package::MANIFEST);
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("{} has no {}", source.display(), package::MANIFEST))?;
    let file: ModuleFile =
        toml::from_str(&text).with_context(|| format!("{} not parsed", path.display()))?;
    if !package::valid_id(&file.module.id) {
        bail!(
            "module id \"{}\" — expected vendor.module in ASCII letters",
            file.module.id
        );
    }
    Ok(file.module.id)
}

/// Checks the module in the source the same way as when loading the site.
fn validate(root: &Path, source: &Path, id: &str) -> anyhow::Result<Package> {
    let (project, _) = Project::load_lenient(root);
    let mut diags = Vec::new();
    let found = package::inspect(source, id, &project.config, &mut diags);
    let errors: Vec<String> = diags
        .iter()
        .filter(|d| d.is_error())
        .map(ToString::to_string)
        .collect();
    match found {
        Some(p) if errors.is_empty() => Ok(p),
        _ => bail!("module {id} failed the check:\n{}", errors.join("\n")),
    }
}

/// Puts the module in place and checks that the site loads with it; rolls back otherwise.
fn install(root: &Path, source: &Path, id: &str, replace: bool) -> anyhow::Result<String> {
    let modules = root.join(MODULES);
    std::fs::create_dir_all(&modules)?;
    let target = modules.join(id);
    let staging = modules.join(format!(".{id}.new"));
    let backup = modules.join(format!(".{id}.old"));
    for dir in [&staging, &backup] {
        if dir.exists() {
            std::fs::remove_dir_all(dir)?;
        }
    }
    copy(source, &staging)?;
    if replace {
        std::fs::rename(&target, &backup)?;
    }
    std::fs::rename(&staging, &target)?;
    let (project, diags) = Project::load_lenient(root);
    let loaded = project.packages.iter().any(|p| p.id() == id && p.enabled);
    let disabled = project.config.modules.disabled.iter().any(|d| d == id);
    if !loaded && !disabled {
        std::fs::remove_dir_all(&target)?;
        if replace {
            std::fs::rename(&backup, &target)?;
        }
        let errors: Vec<String> = diags
            .iter()
            .filter(|d| d.is_error() && d.file.contains(id))
            .map(ToString::to_string)
            .collect();
        bail!(
            "the site with module {id} does not load:\n{}",
            errors.join("\n")
        );
    }
    if backup.exists() {
        std::fs::remove_dir_all(&backup)?;
    }
    checksum(&target)
}

pub fn add(root: &Path, source: &Path, update: bool, force: bool) -> anyhow::Result<ExitCode> {
    require_project(root)?;
    let id = source_id(source)?;
    let package = validate(root, source, &id)?;
    let version = package.manifest.module.version.clone();
    let mut lock = read_lock(root)?;
    let installed = root.join(MODULES).join(&id).is_dir();
    match (installed, update) {
        (true, false) => {
            bail!("module {id} is already installed — to update: bystrex module update")
        }
        (false, true) => bail!("module {id} is not installed — to install: bystrex module add"),
        _ => {}
    }
    if let Some(old) = lock.module.iter().find(|m| m.id == id) {
        let newer = match (
            semver::Version::parse(&version),
            semver::Version::parse(&old.version),
        ) {
            (Ok(new), Ok(old)) => new > old,
            _ => false,
        };
        if update && !newer && !force {
            bail!(
                "version {} is installed, the source has {version}, which is not newer; to replace anyway: --force",
                old.version
            );
        }
    }
    let wants = &package.manifest.permissions;
    let list = |v: &[String]| {
        if v.is_empty() {
            "—".to_owned()
        } else {
            v.join(", ")
        }
    };
    println!(
        "Module {id} {version} requests: infoblock read — {}; write — {}; HTTP — {}; mail — {}",
        list(&wants.iblocks.read),
        list(&wants.iblocks.write),
        list(&wants.http),
        if wants.mail { "yes" } else { "no" }
    );
    let sha256 = install(root, source, &id, installed)?;
    lock.module.retain(|m| m.id != id);
    lock.module.push(Locked {
        id: id.clone(),
        version: version.clone(),
        sha256,
    });
    write_lock(root, &mut lock)?;
    let verb = if update { "updated to" } else { "installed," };
    println!("Module {id} {verb} version {version}. Settings: /bitrix/admin/settings.php?mid={id}");
    Ok(ExitCode::SUCCESS)
}

pub fn list(root: &Path, json: bool) -> anyhow::Result<ExitCode> {
    require_project(root)?;
    let (project, _) = Project::load_lenient(root);
    let lock = read_lock(root)?;
    let mut rows = Vec::new();
    for p in &project.packages {
        let locked = lock.module.iter().find(|m| m.id == p.id());
        let state = match locked {
            None => "not in modules.lock",
            Some(l) if checksum(&p.dir)? != l.sha256 => "changed after installation",
            Some(_) => "as installed",
        };
        rows.push(serde_json::json!({
            "id": p.id(),
            "name": p.manifest.module.name,
            "version": p.manifest.module.version,
            "enabled": p.enabled,
            "files": state,
        }));
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
    } else if rows.is_empty() {
        println!("No modules. To install: bystrex module add <module folder>");
    } else {
        for r in &rows {
            let on = if r["enabled"] == true { "on" } else { "off" };
            println!(
                "{}  {}  {}  {on}, {}",
                r["id"].as_str().unwrap_or_default(),
                r["version"].as_str().unwrap_or_default(),
                r["name"].as_str().unwrap_or_default(),
                r["files"].as_str().unwrap_or_default()
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub fn remove(root: &Path, id: &str) -> anyhow::Result<ExitCode> {
    require_project(root)?;
    let dir = root.join(MODULES).join(id);
    if !package::valid_id(id) || !dir.is_dir() {
        bail!("module {id} is not installed");
    }
    std::fs::remove_dir_all(&dir)?;
    let mut lock = read_lock(root)?;
    lock.module.retain(|m| m.id != id);
    write_lock(root, &mut lock)?;
    package::set_enabled(root, id, true)?;
    println!(
        "Module {id} deleted. Settings remain in settings/modules/{id}.toml and data/secrets/{id}.toml."
    );
    Ok(ExitCode::SUCCESS)
}

pub use crate::module_new::new;
