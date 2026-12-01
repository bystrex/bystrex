//! Linked records for one response: files, elements and sections
//! referenced by properties. Each record is read from the database once.

use std::collections::HashMap;

use bystrex_core::Project;
use bystrex_db::elements::{self, ElementRow};
use bystrex_db::media::Item;
use bystrex_db::references::{self, ReferenceItem};
use bystrex_db::sections::{self, SectionRow};
use bystrex_db::{iblocks, Db, DbError};

use super::file::{FileRef, Files};
use super::iblock::{addr, Addr};

pub struct Loader<'a> {
    pub db: &'a Db,
    files: Files,
    elements: HashMap<i64, Option<ElementRow>>,
    sections: HashMap<i64, Option<SectionRow>>,
    chains: HashMap<i64, Vec<SectionRow>>,
    addrs: HashMap<i64, Addr>,
    /// (reference table, external code) → reference table record.
    references: HashMap<(String, String), Option<ReferenceItem>>,
}

impl<'a> Loader<'a> {
    pub async fn new(db: &'a Db, project: &Project) -> Result<Self, DbError> {
        let addrs = iblocks::list(db)
            .await?
            .into_iter()
            .filter_map(|row| {
                let schema = project.iblocks.iter().find(|s| s.code() == row.code)?;
                Some((row.id, addr(project, schema)))
            })
            .collect();
        Ok(Self {
            db,
            files: Files::default(),
            elements: HashMap::new(),
            sections: HashMap::new(),
            chains: HashMap::new(),
            addrs,
            references: HashMap::new(),
        })
    }

    /// Infoblock address fields; empty for an undescribed one.
    pub fn addr(&self, iblock_id: i64) -> Addr {
        self.addrs.get(&iblock_id).cloned().unwrap_or_default()
    }

    /// The path from the root to the section.
    pub async fn chain(&mut self, id: i64) -> Result<&[SectionRow], DbError> {
        if !self.chains.contains_key(&id) {
            let chain = sections::chain(self.db, id).await?;
            self.chains.insert(id, chain);
        }
        Ok(self.chains.get(&id).map_or(&[], Vec::as_slice))
    }

    pub async fn file(&mut self, file: &FileRef<'_>) -> Result<Option<&Item>, DbError> {
        self.files.get(self.db, file).await
    }

    pub async fn file_id(&mut self, id: Option<i64>) -> Result<Option<&Item>, DbError> {
        match id {
            Some(id) => self.files.get(self.db, &FileRef::Id(id)).await,
            None => Ok(None),
        }
    }

    /// An element visible to the visitor: active and within its active dates.
    pub async fn element(&mut self, id: i64) -> Result<Option<&ElementRow>, DbError> {
        if !self.elements.contains_key(&id) {
            let row = elements::visible_by_ids(self.db, &[id]).await?.pop();
            self.elements.insert(id, row);
        }
        Ok(self.elements.get(&id).and_then(Option::as_ref))
    }

    /// An active section.
    pub async fn section(&mut self, id: i64) -> Result<Option<&SectionRow>, DbError> {
        if !self.sections.contains_key(&id) {
            let row = sections::by_id(self.db, id).await?.filter(|s| s.active);
            self.sections.insert(id, row);
        }
        Ok(self.sections.get(&id).and_then(Option::as_ref))
    }

    /// A reference table record by external code.
    pub async fn reference_item(
        &mut self,
        reference: &str,
        xml_id: &str,
    ) -> Result<Option<&ReferenceItem>, DbError> {
        let key = (reference.to_owned(), xml_id.to_owned());
        if !self.references.contains_key(&key) {
            let item = references::by_xml_id(self.db, reference, xml_id).await?;
            self.references.insert(key.clone(), item);
        }
        Ok(self.references.get(&key).and_then(Option::as_ref))
    }
}
