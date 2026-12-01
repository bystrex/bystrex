//! The site search index: opening, filling from the database and `pages/` pages.
//!
//! The index is derived data. An index error does not crash the site: lists
//! are shown from the database without a filter, search returns empty results.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use bystrex_core::Project;
use bystrex_db::elements::ElementRow;
use bystrex_db::{elements, iblocks, sections, Db};
use bystrex_search::doc::timestamp;
use bystrex_search::{default_dir, DocKind, IndexDoc, SearchError, SearchIndex};
use tokio::sync::mpsc;

use crate::error::WebError;
use crate::site::Site;

/// How many elements are read from the database at a time.
const BATCH: u32 = 500;

/// Opens the project index. If the filter schema is the same as in `previous`,
/// reuses it and updates only the pages. A new index is filled from the database.
pub async fn open(
    root: &Path,
    project: &Project,
    db: &Db,
    previous: Option<Arc<SearchIndex>>,
) -> Option<Arc<SearchIndex>> {
    let result = async {
        let fingerprint = SearchIndex::fingerprint_for(&project.iblocks);
        if let Some(index) = previous.filter(|i| i.fingerprint() == fingerprint) {
            let pages = page_docs(project);
            let same = index.clone();
            blocking(move || same.replace_kind(DocKind::Page, pages)).await?;
            return Ok(index);
        }
        let dir = default_dir(root);
        let iblocks = project.iblocks.clone();
        let (index, empty) = blocking(move || SearchIndex::open(&dir, &iblocks)).await?;
        let index = Arc::new(index);
        if empty {
            let count = reindex(project, db, index.clone()).await?;
            tracing::info!(count, "search index built");
        }
        Ok::<_, WebError>(index)
    };
    match result.await {
        Ok(index) => Some(index),
        Err(error) => {
            tracing::warn!(%error, "search index unavailable: filter and search are off");
            None
        }
    }
}

async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, SearchError> + Send + 'static,
) -> Result<T, WebError> {
    tokio::task::spawn_blocking(job)
        .await
        .map_err(|e| WebError::Io(std::io::Error::other(e.to_string())))?
        .map_err(WebError::from)
}

/// Rebuilds the project index in `data/index/`, for `bystrex reindex` and import.
pub async fn reindex_project(root: &Path, db: &Db) -> Result<usize, WebError> {
    let (project, _) = Project::load_lenient(root);
    let dir = default_dir(root);
    let iblocks = project.iblocks.clone();
    let (index, _) = blocking(move || SearchIndex::open(&dir, &iblocks)).await?;
    reindex(&project, db, Arc::new(index)).await
}

/// Rebuilds the whole index: elements from the database in batches and project pages.
pub async fn reindex(
    project: &Project,
    db: &Db,
    index: Arc<SearchIndex>,
) -> Result<usize, WebError> {
    type Item = Result<IndexDoc, SearchError>;
    let (tx, mut rx) = mpsc::channel::<Item>(BATCH as usize);
    let writer = tokio::task::spawn_blocking(move || {
        index.rebuild(std::iter::from_fn(move || rx.blocking_recv()))
    });
    if let Err(error) = feed(project, db, &tx).await {
        // The writer gets an error and discards the unfinished rebuild.
        let _ = tx.send(Err(SearchError::Source(error.to_string()))).await;
    }
    drop(tx);
    Ok(writer
        .await
        .map_err(|e| WebError::Io(std::io::Error::other(e.to_string())))??)
}

async fn feed(
    project: &Project,
    db: &Db,
    tx: &mpsc::Sender<Result<IndexDoc, SearchError>>,
) -> Result<(), WebError> {
    let closed = || WebError::Io(std::io::Error::other("index write interrupted"));
    for doc in page_docs(project) {
        tx.send(Ok(doc)).await.map_err(|_| closed())?;
    }
    for row in iblocks::list(db).await? {
        if project.iblock(&row.code).is_none() {
            continue;
        }
        let ancestors = Ancestors::load(db, row.id).await?;
        let mut after = 0;
        loop {
            let batch = elements::batch_after(db, row.id, after, BATCH).await?;
            let Some(last) = batch.last() else { break };
            after = last.id;
            for element in batch {
                let doc = element_doc(project, &row.code, &ancestors, &element);
                tx.send(Ok(doc)).await.map_err(|_| closed())?;
            }
        }
    }
    Ok(())
}

fn element_doc(
    project: &Project,
    iblock: &str,
    ancestors: &Ancestors,
    element: &ElementRow,
) -> IndexDoc {
    // Dates in the database are the site's local time; in the index, UTC seconds.
    let offset = i64::from(project.config.site().utc_offset());
    let utc = |text: &str| match timestamp(text) {
        0 => 0,
        t => t - offset,
    };
    IndexDoc {
        kind: DocKind::Element,
        id: element.id,
        iblock: iblock.to_owned(),
        sections: element
            .section_id
            .map(|s| ancestors.of(s))
            .unwrap_or_default(),
        title: element.name.clone(),
        text: [&element.preview_text, &element.detail_text]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n"),
        url: element.url.clone(),
        sort: element.sort,
        date: element.active_from.as_deref().map_or(0, utc),
        until: element.active_to.as_deref().map_or(0, utc),
        // Like `DATE_CHANGE` in Bitrix search: the active-from date or the edit.
        changed: element
            .active_from
            .as_deref()
            .or(element.updated_at.as_deref())
            .map_or(0, utc),
        tags: element
            .tags
            .as_deref()
            .map(bystrex_core::tags::split)
            .unwrap_or_default(),
        props: element.props_map(),
    }
}

/// Updates one element in the index after a write or deletion. The index is
/// derived data: an error is logged, the database write is not cancelled,
/// `bystrex reindex` restores the index.
pub(crate) async fn update_element(site: &Site, db: &Db, id: i64) {
    let Some(index) = site.search.clone() else {
        return;
    };
    let result = async {
        let element = elements::by_id(db, id).await?.filter(|e| e.active);
        let doc = match element {
            Some(element) => {
                let schema = site
                    .iblock_ids
                    .get(&element.iblock_id)
                    .and_then(|i| site.project.iblocks.get(*i));
                match schema {
                    Some(schema) => {
                        let ancestors = Ancestors::load(db, element.iblock_id).await?;
                        Some(element_doc(
                            &site.project,
                            schema.code(),
                            &ancestors,
                            &element,
                        ))
                    }
                    None => None,
                }
            }
            None => None,
        };
        blocking(move || index.put_element(id, doc.as_ref())).await
    };
    if let Err(error) = result.await {
        tracing::warn!(%error, id, "the element was not updated in the search index");
    }
}

/// Section → itself and all ancestors: the element is found in parent section lists too.
struct Ancestors(HashMap<i64, Option<i64>>);

impl Ancestors {
    async fn load(db: &Db, iblock_id: i64) -> Result<Self, WebError> {
        Ok(Self(
            sections::parents(db, iblock_id)
                .await?
                .into_iter()
                .collect(),
        ))
    }

    fn of(&self, section: i64) -> Vec<i64> {
        let mut out = vec![section];
        let mut current = section;
        while let Some(Some(parent)) = self.0.get(&current) {
            if out.contains(parent) || out.len() > 64 {
                break;
            }
            out.push(*parent);
            current = *parent;
        }
        out
    }
}

/// Pages from `pages/`: text without markup and without template engine inserts.
fn page_docs(project: &Project) -> Vec<IndexDoc> {
    project
        .pages
        .iter()
        .enumerate()
        .map(|(i, page)| IndexDoc {
            kind: DocKind::Page,
            id: i64::try_from(i).unwrap_or(0),
            iblock: String::new(),
            sections: Vec::new(),
            title: page.title.clone().unwrap_or_default(),
            text: without_template_tags(&page.body),
            url: Some(page.url.clone()),
            sort: 500,
            date: 0,
            until: 0,
            changed: 0,
            // The `tags` page property, like Bitrix search's `page_tag_property`.
            tags: page
                .properties
                .get("tags")
                .map(|t| bystrex_core::tags::split(t))
                .unwrap_or_default(),
            props: serde_json::Map::new(),
        })
        .collect()
}

fn without_template_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['{']) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let close = if tail.starts_with("{{") {
            "}}"
        } else if tail.starts_with("{%") {
            "%}"
        } else if tail.starts_with("{#") {
            "#}"
        } else {
            out.push('{');
            rest = &tail[1..];
            continue;
        };
        rest = tail.find(close).map_or("", |end| &tail[end + 2..]);
    }
    out.push_str(rest);
    out
}

impl crate::AppState {
    /// Rebuilds the search index after a bulk write bypassing
    /// `save_element` (the 1C exchange). The project is reloaded: the import may have
    /// added an infoblock or properties. Returns the number of documents.
    pub async fn reindex(&self) -> Result<usize, WebError> {
        let site = self.reload().await?;
        let Some(index) = site.search.clone() else {
            return Ok(0);
        };
        reindex(&site.project, self.db(), index).await
    }
}
