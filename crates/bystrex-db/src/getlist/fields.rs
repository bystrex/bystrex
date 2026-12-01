//! Element fields in filtering and sorting and their values for comparison.

use super::model::{Ctx, Element};
use super::value::{stored_date, Val};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field {
    Id,
    Sort,
    IblockId,
    Name,
    Code,
    XmlId,
    Tags,
    PreviewText,
    DetailText,
    Searchable,
    Active,
    DateFrom,
    DateTo,
    Created,
    Updated,
    IblockCode,
    IblockType,
    SectionId,
    ShowCounter,
}

/// How field values are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Domain {
    Num,
    Text,
    /// Y/N: without a prefix, case-insensitive equality, not a mask.
    Flag,
    /// The condition value is a date in the site format; compared in seconds.
    Date,
}

impl Field {
    /// A field in a filter key; case matters.
    pub fn filter(name: &str) -> Option<Self> {
        Some(match name {
            "ID" => Self::Id,
            "SORT" => Self::Sort,
            "IBLOCK_ID" => Self::IblockId,
            "NAME" => Self::Name,
            "CODE" => Self::Code,
            "XML_ID" | "EXTERNAL_ID" => Self::XmlId,
            "TAGS" => Self::Tags,
            "PREVIEW_TEXT" => Self::PreviewText,
            "DETAIL_TEXT" => Self::DetailText,
            "SEARCHABLE_CONTENT" => Self::Searchable,
            "ACTIVE" => Self::Active,
            "DATE_ACTIVE_FROM" => Self::DateFrom,
            "DATE_ACTIVE_TO" => Self::DateTo,
            "DATE_CREATE" => Self::Created,
            "TIMESTAMP_X" => Self::Updated,
            "IBLOCK_CODE" => Self::IblockCode,
            "IBLOCK_TYPE" => Self::IblockType,
            "IBLOCK_SECTION_ID" => Self::SectionId,
            "SHOW_COUNTER" => Self::ShowCounter,
            _ => return None,
        })
    }

    /// A sort field; the name is already uppercase.
    pub fn order(name: &str) -> Option<Self> {
        Some(match name {
            "ACTIVE_FROM" => Self::DateFrom,
            "ACTIVE_TO" => Self::DateTo,
            "CREATED" => Self::Created,
            "IBLOCK_TYPE" | "SEARCHABLE_CONTENT" => return None,
            other => return Self::filter(other),
        })
    }

    /// A linked element field: `PROPERTY_BRAND.NAME`; case does not matter.
    pub fn linked(name: &str) -> Option<Self> {
        Self::order(&name.to_ascii_uppercase())
    }

    pub fn domain(self) -> Domain {
        match self {
            Self::Id | Self::Sort | Self::IblockId | Self::SectionId | Self::ShowCounter => {
                Domain::Num
            }
            Self::Active => Domain::Flag,
            Self::DateFrom | Self::DateTo | Self::Created | Self::Updated => Domain::Date,
            _ => Domain::Text,
        }
    }

    /// Field key in a result row.
    pub fn row_key(self) -> &'static str {
        match self {
            Self::Id => "ID",
            Self::Sort => "SORT",
            Self::IblockId => "IBLOCK_ID",
            Self::Name => "NAME",
            Self::Code => "CODE",
            Self::XmlId => "XML_ID",
            Self::Tags => "TAGS",
            Self::PreviewText => "PREVIEW_TEXT",
            Self::DetailText => "DETAIL_TEXT",
            Self::Searchable => "SEARCHABLE_CONTENT",
            Self::Active => "ACTIVE",
            Self::DateFrom => "ACTIVE_FROM",
            Self::DateTo => "ACTIVE_TO",
            Self::Created => "DATE_CREATE",
            Self::Updated => "TIMESTAMP_X",
            Self::IblockCode => "IBLOCK_CODE",
            Self::IblockType => "IBLOCK_TYPE_ID",
            Self::SectionId => "IBLOCK_SECTION_ID",
            Self::ShowCounter => "SHOW_COUNTER",
        }
    }
}

fn some_text(text: Option<&str>) -> Option<Val> {
    text.filter(|t| !t.is_empty())
        .map(|t| Val::Text(t.to_owned()))
}

fn date(text: Option<&str>) -> Option<Val> {
    text.and_then(stored_date).map(|s| Val::Num(s as f64))
}

/// Searchable content: the name and texts separated by newlines.
pub(crate) fn searchable(el: &Element) -> String {
    let i = &el.item;
    [
        Some(i.name.as_str()),
        i.preview_text.as_deref(),
        i.detail_text.as_deref(),
    ]
    .into_iter()
    .flatten()
    .filter(|t| !t.is_empty())
    .collect::<Vec<_>>()
    .join("\r\n")
}

/// Value of an element field; `None` means empty.
pub(crate) fn field_val(ctx: &Ctx, el: &Element, field: Field) -> Option<Val> {
    let i = &el.item;
    let iblock = ctx.iblocks.get(&i.iblock_id);
    match field {
        Field::Id => Some(Val::Num(i.id as f64)),
        Field::Sort => Some(Val::Num(i.sort as f64)),
        Field::IblockId => Some(Val::Num(i.iblock_id as f64)),
        Field::Name => some_text(Some(&i.name)),
        Field::Code => some_text(Some(&i.code)),
        Field::XmlId => some_text(i.xml_id.as_deref()),
        Field::Tags => some_text(i.tags.as_deref()),
        Field::PreviewText => some_text(i.preview_text.as_deref()),
        Field::DetailText => some_text(i.detail_text.as_deref()),
        Field::Searchable => some_text(Some(&searchable(el))),
        Field::Active => Some(Val::Text(if i.active { "Y" } else { "N" }.into())),
        Field::DateFrom => date(i.active_from.as_deref()),
        Field::DateTo => date(i.active_to.as_deref()),
        Field::Created => date(i.created_at.as_deref()),
        Field::Updated => date(i.updated_at.as_deref()),
        Field::IblockCode => some_text(iblock.map(|b| b.code.as_str())),
        Field::IblockType => some_text(
            iblock
                .and_then(|b| b.header.as_ref())
                .and_then(|h| h.type_id.as_deref()),
        ),
        Field::SectionId => i.section_id.map(|s| Val::Num(s as f64)),
        Field::ShowCounter => None,
    }
}
