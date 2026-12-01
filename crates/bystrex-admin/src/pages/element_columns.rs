//! Element list columns: which can be shown in the "Configure"
//! dialog and how a column value is output.

use serde_json::{Map, Value};

use super::iblock;
use crate::list_settings::ColumnDef;
use crate::view::Cell;

const fn col(title: &'static str, field: &'static str, default: bool) -> ColumnDef {
    ColumnDef {
        title,
        field,
        default,
    }
}

/// Columns: the first five are visible by default.
pub(super) const COLUMNS: &[ColumnDef] = &[
    col("Name", "NAME", true),
    col("Active", "ACTIVE", true),
    col("Sort", "SORT", true),
    col("Modified", "TIMESTAMP_X", true),
    col("ID", "ID", true),
    col("Symbolic code", "CODE", false),
    col("External code", "XML_ID", false),
    col("Tags", "TAGS", false),
    col("Active from", "DATE_ACTIVE_FROM", false),
    col("Active to", "DATE_ACTIVE_TO", false),
    col("Created", "DATE_CREATE", false),
];

/// A column value in a row; `edit` is the element form address for the name.
pub(super) fn cell(field: &str, row: &Map<String, Value>, edit: &str) -> Cell {
    let text = iblock::text(row, field);
    match field {
        "NAME" => Cell::link(text, edit),
        "ACTIVE" => Cell::flag(text == "Y"),
        "ID" | "SORT" => Cell::num(text.parse().unwrap_or(0)),
        _ => Cell::text(text),
    }
}
