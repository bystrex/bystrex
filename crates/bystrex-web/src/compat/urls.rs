//! Addresses by templates from component parameters: `DETAIL_URL`, `SECTION_URL`,
//! `IBLOCK_URL` (`SetUrlTemplates` of the previous system's selection). An empty template
//! gives the address from the infoblock masks. The complex component passes the addresses
//! of its SEF folder this way.

use bystrex_core::urlmask::{MaskKind, MaskVars, UrlMask};
use bystrex_db::elements::ElementRow;
use bystrex_db::sections::SectionRow;
use bystrex_db::DbError;
use serde_json::{json, Map, Value};

use super::iblock::Addr;
use super::loader::Loader;
use super::params::text;

/// The call's address templates; `None` means no template is set.
#[derive(Default)]
pub struct UrlTemplates {
    detail: Option<UrlMask>,
    section: Option<UrlMask>,
    list: Option<UrlMask>,
}

fn base<'a>(a: &'a Addr, iblock_id: i64) -> MaskVars<'a> {
    MaskVars {
        site_dir: &a.lang_dir,
        server_name: &a.server_name,
        lang: &a.lid,
        iblock_type_id: &a.type_id,
        iblock_id: Some(iblock_id),
        iblock_code: &a.code,
        iblock_external_id: a.xml_id.as_deref().unwrap_or(""),
        ..MaskVars::default()
    }
}

impl UrlTemplates {
    pub fn new(params: &Map<String, Value>) -> Self {
        let mask = |key: &str, kind: MaskKind| {
            let template = text(params, key);
            (!template.is_empty()).then(|| UrlMask::parse(&template, kind))
        };
        Self {
            detail: mask("DETAIL_URL", MaskKind::Element),
            section: mask("SECTION_URL", MaskKind::Section),
            list: mask("IBLOCK_URL", MaskKind::List),
        }
    }

    /// The element address; the section in the address is the element's main section.
    pub async fn element(
        &self,
        loader: &mut Loader<'_>,
        el: &ElementRow,
    ) -> Result<Option<String>, DbError> {
        let Some(mask) = &self.detail else {
            return Ok(None);
        };
        let chain = match el.section_id {
            Some(id) => loader.chain(id).await?.to_vec(),
            None => Vec::new(),
        };
        let path: Vec<&str> = chain.iter().map(|s| s.code.as_str()).collect();
        let a = loader.addr(el.iblock_id);
        Ok(Some(mask.render_path(&MaskVars {
            section_id: el.section_id,
            section_code: chain.last().map_or("", |s| s.code.as_str()),
            section_path: &path,
            element_id: Some(el.id),
            element_code: &el.code,
            external_id: el.xml_id.as_deref().unwrap_or(""),
            ..base(&a, el.iblock_id)
        })))
    }

    /// The section address.
    pub async fn section(
        &self,
        loader: &mut Loader<'_>,
        s: &SectionRow,
    ) -> Result<Option<String>, DbError> {
        let Some(mask) = &self.section else {
            return Ok(None);
        };
        let chain = loader.chain(s.id).await?.to_vec();
        let path: Vec<&str> = chain.iter().map(|s| s.code.as_str()).collect();
        let a = loader.addr(s.iblock_id);
        Ok(Some(mask.render_path(&MaskVars {
            section_id: Some(s.id),
            section_code: &s.code,
            section_path: &path,
            external_id: s.xml_id.as_deref().unwrap_or(""),
            ..base(&a, s.iblock_id)
        })))
    }

    /// The infoblock list address.
    pub fn list(&self, loader: &Loader<'_>, iblock_id: i64) -> Option<String> {
        let a = loader.addr(iblock_id);
        Some(self.list.as_ref()?.render_path(&base(&a, iblock_id)))
    }
}

/// Replaces the address in the "for template" row if the key is present.
pub fn replace(item: &mut Map<String, Value>, key: &str, url: Option<String>) {
    if let Some(url) = url.filter(|_| item.contains_key(key)) {
        super::put(item, key, json!(url));
    }
}
