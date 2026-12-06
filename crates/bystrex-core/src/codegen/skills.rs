//! Agent skills in `.agents/skills/`, written by the core of the installed
//! version: an agent reads the guide that matches the binary, not one from the
//! internet or from PHP Bitrix. A skill carrying the version mark is replaced on
//! upgrade; once the owner deletes the mark, the file is theirs and stays.

use std::path::{Path, PathBuf};

/// Mark line of a skill the core owns.
const MARK: &str = "<!-- bystrex:skill";

const SKILLS: &[(&str, &str)] = &[
    (
        "writing-bystrex-sites",
        include_str!("../../skills/writing-bystrex-sites.md"),
    ),
    (
        "site-code-and-events",
        include_str!("../../skills/site-code-and-events.md"),
    ),
    (
        "migrating-from-bitrix",
        include_str!("../../skills/migrating-from-bitrix.md"),
    ),
];

/// `CLAUDE.md` for agents that read it instead of `AGENTS.md`.
const CLAUDE: &str = "@AGENTS.md\n";

/// Folder of the skills relative to the project root.
pub const DIR: &str = ".agents/skills";

/// Skill text with the version mark placed after its front matter.
pub(crate) fn render(text: &str) -> String {
    let mark = format!(
        "{MARK} {} — written by `bystrex`, replaced on upgrade; delete this line to keep your edits -->\n",
        env!("CARGO_PKG_VERSION")
    );
    match text
        .strip_prefix("---\n")
        .and_then(|rest| rest.find("\n---\n").map(|end| end + 4 + 5))
    {
        Some(end) => format!("{}\n{mark}{}", &text[..end], &text[end..]),
        None => format!("{mark}\n{text}"),
    }
}

/// Writes the skills and `CLAUDE.md`; returns the files that changed.
pub(crate) fn write(root: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut changed = Vec::new();
    for (name, text) in SKILLS {
        let path = root.join(DIR).join(name).join("SKILL.md");
        let owned = std::fs::read_to_string(&path).map_or(true, |old| old.contains(MARK));
        if owned && super::write_if_changed(&path, &render(text))? {
            changed.push(path);
        }
    }
    let claude = root.join("CLAUDE.md");
    if !claude.exists() {
        super::write_if_changed(&claude, CLAUDE)?;
        changed.push(claude);
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_goes_after_front_matter() {
        let text = render("---\nname: a\ndescription: b\n---\n\n# A\n");
        assert!(text.starts_with("---\nname: a\ndescription: b\n---\n\n<!-- bystrex:skill"));
        assert!(text.ends_with("\n# A\n"));
    }

    #[test]
    fn every_skill_has_front_matter_with_its_name() {
        for (name, text) in SKILLS {
            assert!(text.starts_with(&format!("---\nname: {name}\n")), "{name}");
            assert!(render(text).contains(MARK), "{name}");
        }
    }
}
