//! Element form values: from the database (`GetList` fields, sections, properties) or
//! from the submitted form.

use bystrex_db::elements;
use bystrex_db::getlist::{self, ListParams};
use serde_json::{json, Map, Value};

use super::iblock::IblockCtx;
use super::Page;
use crate::error::AdminError;
use crate::params::Params;

/// Form values: from the database or from the submitted form.
#[derive(Default)]
pub(super) struct Values {
    pub fields: Map<String, Value>,
    pub sections: Vec<String>,
    pub props: Vec<(String, Vec<String>)>,
}

impl Values {
    pub fn text(&self, key: &str) -> String {
        match self.fields.get(key) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        }
    }

    /// The element's own SEO value (`IPROPERTY_TEMPLATES[...]`).
    pub fn seo(&self, key: &str) -> String {
        self.fields
            .get("IPROPERTY_TEMPLATES")
            .and_then(|t| t.get(key))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    }

    pub fn prop(&self, code: &str) -> Vec<String> {
        self.props
            .iter()
            .find(|(c, _)| c == code)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    }
}

fn prop_texts(value: Option<&Value>) -> Vec<String> {
    match value {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items.iter().flat_map(|i| prop_texts(Some(i))).collect(),
        Some(Value::String(s)) => vec![s.clone()],
        Some(other) => vec![other.to_string()],
    }
}

pub(super) async fn from_db(
    page: &Page<'_>,
    ib: &IblockCtx<'_>,
    id: i64,
) -> Result<Option<Values>, AdminError> {
    let params = ListParams {
        filter: [
            ("IBLOCK_ID".to_owned(), json!(ib.id)),
            ("ID".to_owned(), json!(id)),
        ]
        .into_iter()
        .collect(),
        ..ListParams::default()
    };
    let Some(fields) = getlist::list(page.db, &params)
        .await?
        .rows
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    let el = elements::by_id(page.db, id).await?;
    let props = el.as_ref().map(|e| e.props_map()).unwrap_or_default();
    let mut fields = fields;
    if let Some(el) = &el {
        fields.insert(
            "IPROPERTY_TEMPLATES".into(),
            json!({
                "ELEMENT_META_TITLE": el.seo_title.clone().unwrap_or_default(),
                "ELEMENT_META_DESCRIPTION": el.seo_description.clone().unwrap_or_default(),
                "ELEMENT_PAGE_TITLE": el.seo_h1.clone().unwrap_or_default(),
                "ELEMENT_META_KEYWORDS": el.seo_keywords.clone().unwrap_or_default(),
            }),
        );
    }
    Ok(Some(Values {
        fields,
        sections: elements::section_ids(page.db, id)
            .await?
            .iter()
            .map(i64::to_string)
            .collect(),
        props: props
            .iter()
            .map(|(code, v)| (code.clone(), prop_texts(Some(v))))
            .collect(),
    }))
}

const TEXT_FIELDS: &[&str] = &[
    "NAME",
    "CODE",
    "XML_ID",
    "SORT",
    "ACTIVE_FROM",
    "ACTIVE_TO",
    "PREVIEW_TEXT",
    "DETAIL_TEXT",
    "TAGS",
];

/// The element's own SEO; empty means the infoblock template.
pub(super) const SEO_FIELDS: &[&str] = &[
    "ELEMENT_META_TITLE",
    "ELEMENT_META_KEYWORDS",
    "ELEMENT_META_DESCRIPTION",
    "ELEMENT_PAGE_TITLE",
];

pub(super) fn from_form(form: &Params) -> Values {
    let mut fields = Map::new();
    for key in TEXT_FIELDS {
        fields.insert((*key).into(), json!(form.get(key).unwrap_or_default()));
    }
    let seo: Map<String, Value> = SEO_FIELDS
        .iter()
        .map(|key| {
            let value = form.get(&format!("IPROPERTY_TEMPLATES[{key}]"));
            ((*key).to_owned(), json!(value.unwrap_or_default()))
        })
        .collect();
    fields.insert("IPROPERTY_TEMPLATES".into(), Value::Object(seo));
    fields.insert(
        "ACTIVE".into(),
        json!(if form.flag("ACTIVE") { "Y" } else { "N" }),
    );
    Values {
        fields,
        sections: form
            .all("IBLOCK_SECTION[]")
            .iter()
            .map(|s| (*s).to_owned())
            .collect(),
        props: form
            .nested("PROP")
            .into_iter()
            .map(|(code, values)| {
                (
                    code,
                    values
                        .into_iter()
                        .filter(|v| !v.trim().is_empty())
                        .collect(),
                )
            })
            .collect(),
    }
}
