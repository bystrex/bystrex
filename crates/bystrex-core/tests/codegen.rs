#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Generating `local/php_interface/bystrex.d.ts` and the `AGENTS.md` block from the sample site schema.

use std::path::{Path, PathBuf};

use bystrex_core::{codegen, Project};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn starter() -> (tempfile::TempDir, Project) {
    let dir = tempfile::tempdir().unwrap();
    copy_dir(
        &repo().join("crates/bystrex-cli/templates/site"),
        dir.path(),
    );
    let (project, diagnostics) = Project::load_lenient(dir.path());
    assert!(diagnostics.iter().all(|d| !d.is_error()), "{diagnostics:?}");
    (dir, project)
}

#[test]
fn dts_describes_site_iblocks_and_enabled_events() {
    let (_dir, mut project) = starter();
    let dts = codegen::dts(&project);
    assert!(dts.contains("  news: BxProps_news;"), "{dts}");
    let news = project.iblock("news").unwrap();
    for p in &news.properties {
        assert!(dts.contains(&format!("  {}?: ", p.code)), "{}", p.code);
    }
    assert!(dts.contains("\"before:element.save\": BxElementSave;"));
    assert!(dts.contains("OnBeforeIBlockElementAdd"));
    assert!(!dts.contains("calc:price"), "the catalog module is off");
    project.config.modules.catalog = true;
    assert!(codegen::dts(&project).contains("\"calc:price\""));
}

#[test]
fn agents_block_is_replaced_in_place_and_written_once() {
    let (dir, project) = starter();
    let path = dir.path().join("AGENTS.md");
    let own = std::fs::read_to_string(&path).unwrap();

    let changed = codegen::write(&project).unwrap();
    for file in ["AGENTS.md", "local/php_interface/bystrex.d.ts"] {
        assert!(changed.contains(&dir.path().join(file)), "{changed:?}");
    }
    let first = std::fs::read_to_string(&path).unwrap();
    assert!(first.starts_with(&own), "the site owner's text is kept");
    assert!(first.contains("### News — `news`"), "{first}");
    assert!(first.contains("| `after:element.save` | OnAfterIBlockElementAdd"));
    assert!(dir
        .path()
        .join("local/php_interface/bystrex.d.ts")
        .is_file());

    // Writing again without changes touches nothing.
    assert!(codegen::write(&project).unwrap().is_empty());

    // An edit inside the block is lost, the text after the block stays.
    let edited = first.replace("### News", "### Old") + "\n## Own\n";
    std::fs::write(&path, &edited).unwrap();
    codegen::write(&project).unwrap();
    let again = std::fs::read_to_string(&path).unwrap();
    assert!(again.contains("### News — `news`") && !again.contains("### Old"));
    assert!(again.ends_with("## Own\n"), "{again}");
    assert_eq!(again.matches("bystrex:auto —").count(), 1);
}

#[test]
fn agents_file_is_created_when_missing() {
    let (dir, project) = starter();
    std::fs::remove_file(dir.path().join("AGENTS.md")).unwrap();
    codegen::write(&project).unwrap();
    let text = std::fs::read_to_string(dir.path().join("AGENTS.md")).unwrap();
    assert!(text.starts_with("# AGENTS.md"));
    assert!(text.contains(&codegen::agents_block(&project)));
}

#[test]
fn skills_follow_the_version_and_spare_owned_files() {
    let (dir, project) = starter();
    codegen::write(&project).unwrap();
    let skills = dir.path().join(codegen::SKILLS_DIR);
    let ours = skills.join("writing-bystrex-sites/SKILL.md");
    let text = std::fs::read_to_string(&ours).unwrap();
    assert!(text.starts_with("---\nname: writing-bystrex-sites\n"));
    assert!(text.contains(env!("CARGO_PKG_VERSION")));
    assert!(skills.join("migrating-from-bitrix/SKILL.md").is_file());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("CLAUDE.md")).unwrap(),
        "@AGENTS.md\n"
    );

    // A stale skill with the mark is replaced.
    std::fs::write(&ours, text.replace("# Writing", "# Stale")).unwrap();
    codegen::write(&project).unwrap();
    assert_eq!(std::fs::read_to_string(&ours).unwrap(), text);

    // Without the mark the file is the owner's; an own CLAUDE.md stays too.
    let own_skill = "---\nname: writing-bystrex-sites\n---\nmine\n";
    std::fs::write(&ours, own_skill).unwrap();
    std::fs::write(dir.path().join("CLAUDE.md"), "own\n").unwrap();
    assert!(codegen::write(&project).unwrap().is_empty());
    assert_eq!(std::fs::read_to_string(&ours).unwrap(), own_skill);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("CLAUDE.md")).unwrap(),
        "own\n"
    );
}
