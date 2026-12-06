//! Generated hints for the developer and AI agent: `local/php_interface/bystrex.d.ts`
//! a block in `AGENTS.md` and the agent skills in `.agents/skills/`. A file is written only if its text changed; otherwise
//! the dev server would reread the project in a loop.

use std::path::{Path, PathBuf};

use crate::Project;

mod agents;
mod dts;
mod dts_compat;
mod skills;

pub use skills::DIR as SKILLS_DIR;

pub use dts::render as dts;

/// Path of `bystrex.d.ts` relative to the project root.
pub const DTS_FILE: &str = "local/php_interface/bystrex.d.ts";
pub const AGENTS_FILE: &str = "AGENTS.md";

/// The `AGENTS.md` block with markers written by the core.
pub fn agents_block(project: &Project) -> String {
    agents::block(project)
}

/// Updates the generated files; returns those that actually changed.
pub fn write(project: &Project) -> std::io::Result<Vec<PathBuf>> {
    let root = &project.root;
    let mut changed = Vec::new();
    let agents_path = root.join(AGENTS_FILE);
    let existing = std::fs::read_to_string(&agents_path).ok();
    let agents = agents::merge(existing.as_deref(), &agents::block(project));
    if write_if_changed(&agents_path, &agents)? {
        changed.push(agents_path);
    }
    let dts_path = root.join(DTS_FILE);
    if write_if_changed(&dts_path, &dts::render(project))? {
        changed.push(dts_path);
    }
    changed.extend(skills::write(root)?);
    Ok(changed)
}

fn write_if_changed(path: &Path, text: &str) -> std::io::Result<bool> {
    if std::fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text)?;
    Ok(true)
}
