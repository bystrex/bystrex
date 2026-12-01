//! Infoblock sections in a menu (`sections` in the menu file), like
//! `bitrix:menu.sections`: active sections whose parents are active too, up to
//! the given depth, in tree order, as a flat list. An item has the parameters
//! `FROM_IBLOCK`, `IS_PARENT` and `DEPTH_LEVEL`: `bx:menu` sets the level by them,
//! like the Bitrix menu component.

use std::collections::{BTreeMap, HashSet};

use bystrex_core::menu::MenuItem;
use bystrex_db::sections::SectionRow;

/// The parameter that marks an item as an infoblock section.
pub(crate) const FROM_IBLOCK: &str = "FROM_IBLOCK";

/// Menu items from the section tree (`sections::tree`: depth from 0).
pub(crate) fn items(tree: &[(SectionRow, usize)], depth: usize) -> Vec<MenuItem> {
    let mut hidden = HashSet::new();
    let mut rows: Vec<(MenuItem, usize)> = Vec::new();
    for (section, level) in tree {
        let parent_hidden = section.parent_id.is_some_and(|p| hidden.contains(&p));
        if !section.active || parent_hidden {
            hidden.insert(section.id);
            continue;
        }
        let level = level + 1;
        if level > depth {
            continue;
        }
        let url = section.url.clone().unwrap_or_default();
        rows.push((
            MenuItem {
                title: section.name.clone(),
                additional: vec![url.clone()],
                url,
                ..MenuItem::default()
            },
            level,
        ));
    }
    let levels: Vec<usize> = rows.iter().map(|(_, l)| *l).collect();
    rows.into_iter()
        .enumerate()
        .map(|(i, (mut item, level))| {
            let parent = levels.get(i + 1).is_some_and(|next| *next > level);
            item.params = BTreeMap::from([
                (FROM_IBLOCK.to_owned(), "Y".to_owned()),
                (
                    "IS_PARENT".to_owned(),
                    if parent { "Y" } else { "N" }.to_owned(),
                ),
                ("DEPTH_LEVEL".to_owned(), level.to_string()),
            ]);
            item
        })
        .collect()
}

/// The level and `IS_PARENT` of a section item; `None` means a regular item.
pub(crate) fn level(item: &MenuItem) -> Option<(usize, bool)> {
    item.params.get(FROM_IBLOCK)?;
    let depth = item
        .params
        .get("DEPTH_LEVEL")
        .and_then(|d| d.trim().parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, bystrex_core::menu::MAX_SECTION_DEPTH);
    let parent = item
        .params
        .get("IS_PARENT")
        .is_some_and(|p| matches!(p.as_str(), "Y" | "1" | "true"));
    Some((depth, parent))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: i64, parent: Option<i64>, active: bool, name: &str) -> SectionRow {
        SectionRow {
            id,
            parent_id: parent,
            active,
            name: name.into(),
            url: Some(format!("/s/{id}/")),
            ..SectionRow::default()
        }
    }

    #[test]
    fn active_sections_to_depth() {
        let tree = vec![
            (row(1, None, true, "A"), 0),
            (row(2, Some(1), true, "A1"), 1),
            (row(3, Some(2), true, "A1x"), 2),
            (row(4, Some(1), false, "Hidden"), 1),
            (row(5, Some(4), true, "Under hidden"), 2),
            (row(6, None, true, "B"), 0),
        ];
        let got = items(&tree, 2);
        let names: Vec<_> = got.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(names, ["A", "A1", "B"]);
        assert_eq!(level(&got[0]), Some((1, true)));
        // Children deeper than the limit do not make the section a parent.
        assert_eq!(level(&got[1]), Some((2, false)));
        assert_eq!(got[1].additional, ["/s/2/"]);
        assert_eq!(level(&MenuItem::default()), None);
    }
}
