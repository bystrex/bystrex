//! Parameter descriptions of core blocks for the "Block parameters" dialog.
//! Groups and their order are as in the component parameters dialog.

use crate::layout::core_component;

/// Parameter group: sort and name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Group {
    pub sort: u32,
    pub title: &'static str,
}

pub const BASE: Group = Group {
    sort: 100,
    title: "Main parameters",
};
pub const DATA_SOURCE: Group = Group {
    sort: 200,
    title: "Data source",
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Infoblock code from `schema/`.
    Iblock,
    /// Menu name from `menu/`.
    Menu,
    /// Web form code from `forms/`.
    Form,
    Number {
        min: i64,
        max: i64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Param {
    pub key: &'static str,
    pub title: &'static str,
    pub group: Group,
    pub kind: Kind,
    pub required: bool,
}

/// A block with parameters: the name for the dialog title and the parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockInfo {
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub params: &'static [Param],
}

const IBLOCK: Param = Param {
    key: "iblock",
    title: "Infoblock",
    group: DATA_SOURCE,
    kind: Kind::Iblock,
    required: true,
};

const BLOCKS: &[BlockInfo] = &[
    BlockInfo {
        name: "menu",
        title: "Menu",
        description: "Menu items from the menu/<name>.toml file",
        params: &[Param {
            key: "name",
            title: "Menu type",
            group: BASE,
            kind: Kind::Menu,
            required: true,
        }],
    },
    BlockInfo {
        name: "form",
        title: "Web form",
        description: "A form from the forms/<code>.toml file",
        params: &[Param {
            key: "name",
            title: "Web form",
            group: BASE,
            kind: Kind::Form,
            required: true,
        }],
    },
    BlockInfo {
        name: "iblock.list",
        title: "Element list",
        description: "Latest infoblock elements",
        params: &[
            IBLOCK,
            Param {
                key: "limit",
                title: "Number of elements",
                group: DATA_SOURCE,
                kind: Kind::Number { min: 1, max: 500 },
                required: false,
            },
        ],
    },
    BlockInfo {
        name: "iblock.sections",
        title: "Infoblock sections",
        description: "Top-level sections",
        params: &[IBLOCK],
    },
];

/// A block with parameters by name (`bx:menu`, `bitrix:menu`, `menu`).
/// Blocks without parameters (search, breadcrumbs) have no dialog.
pub fn info(name: &str) -> Option<&'static BlockInfo> {
    let name = core_component(name);
    BLOCKS.iter().find(|b| b.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synonyms_and_blocks_without_params() {
        assert_eq!(info("bitrix:iblock.list").map(|b| b.params.len()), Some(2));
        assert!(info("bx:search").is_none());
    }
}
