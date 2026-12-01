//! The infoblock of a list or form page: from `IBLOCK_ID`, with the user's permission.

use bystrex_core::schema::IblockSchema;
use bystrex_db::{groups, iblocks, sections};
use serde_json::Value;

use super::Page;
use crate::error::AdminError;
use crate::menu::IBLOCK_PANEL;
use crate::urls;
use crate::view::Choice;

pub(crate) struct IblockCtx<'a> {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub type_id: String,
    pub letter: char,
    pub schema: Option<&'a IblockSchema>,
}

impl IblockCtx<'_> {
    pub fn list_url(&self) -> String {
        urls::element_list(self.id, &self.type_id)
    }

    pub fn edit_url(&self, id: Option<i64>) -> String {
        urls::element_edit(self.id, &self.type_id, id)
    }

    /// Permission to change elements: "Edit" (`W`) and above.
    pub fn can_write(&self) -> bool {
        self.letter >= crate::menu::IBLOCK_WRITE
    }
}

/// The infoblock from the `IBLOCK_ID` parameter; missing means "not found", no permission means denial.
pub(crate) async fn load<'a>(page: &Page<'a>) -> Result<IblockCtx<'a>, AdminError> {
    let id = page
        .req
        .query
        .int("IBLOCK_ID")
        .ok_or(AdminError::NotFound)?;
    let row = iblocks::list(page.db)
        .await?
        .into_iter()
        .find(|r| r.id == id)
        .ok_or(AdminError::NotFound)?;
    let letter = groups::iblock_letter(page.db, &page.viewer.groups, id).await?;
    if letter < IBLOCK_PANEL {
        return Err(AdminError::Forbidden);
    }
    let schema = page.site.project.iblock(&row.code);
    let type_id = schema
        .and_then(|s| s.header.type_id.clone())
        .unwrap_or_else(|| row.code.clone());
    Ok(IblockCtx {
        id,
        code: row.code,
        name: row.name,
        type_id,
        letter,
        schema,
    })
}

/// Infoblock sections to pick from: indentation shows nesting.
pub(crate) async fn section_choices(
    page: &Page<'_>,
    iblock: i64,
) -> Result<Vec<Choice>, AdminError> {
    Ok(sections::tree(page.db, iblock)
        .await?
        .into_iter()
        .map(|(s, depth)| {
            Choice::new(
                s.id.to_string(),
                format!("{}{}", ". ".repeat(depth), s.name),
            )
        })
        .collect())
}

/// A result row field value as text.
pub(crate) fn text(row: &serde_json::Map<String, Value>, key: &str) -> String {
    match row.get(key) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => if *b { "Y" } else { "N" }.into(),
        Some(other) => other.to_string(),
    }
}
