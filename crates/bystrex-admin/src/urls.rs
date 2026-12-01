//! Admin addresses are the same as in the previous system: content managers' bookmarks work.

use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

pub const BASE: &str = "/bitrix/admin/";

pub fn page(name: &str) -> String {
    format!("{BASE}{name}")
}

pub fn enc(value: &str) -> String {
    utf8_percent_encode(value, NON_ALPHANUMERIC).to_string()
}

pub fn element_list(iblock: i64, type_id: &str) -> String {
    format!(
        "{BASE}iblock_element_admin.php?IBLOCK_ID={iblock}&type={}&lang=ru",
        enc(type_id)
    )
}

pub fn element_edit(iblock: i64, type_id: &str, id: Option<i64>) -> String {
    let id = id.map(|id| format!("&ID={id}")).unwrap_or_default();
    format!(
        "{BASE}iblock_element_edit.php?IBLOCK_ID={iblock}&type={}&lang=ru{id}",
        enc(type_id)
    )
}

/// Section list of level `parent` (`None` means the top level).
pub fn section_list(iblock: i64, type_id: &str, parent: Option<i64>) -> String {
    format!(
        "{BASE}iblock_section_admin.php?IBLOCK_ID={iblock}&type={}&lang=ru&find_section_section={}",
        enc(type_id),
        parent.unwrap_or(0)
    )
}

pub fn section_edit(iblock: i64, type_id: &str, id: Option<i64>) -> String {
    let id = id.map(|id| format!("&ID={id}")).unwrap_or_default();
    format!(
        "{BASE}iblock_section_edit.php?IBLOCK_ID={iblock}&type={}&lang=ru{id}",
        enc(type_id)
    )
}
