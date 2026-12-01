use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    #[error("search index: {0}")]
    Tantivy(#[from] tantivy::TantivyError),
    #[error("search index, aggregation: {0}")]
    Json(#[from] serde_json::Error),
    #[error("index folder {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// The document source (the database) failed to return data: the rebuild is cancelled.
    #[error("index document source: {0}")]
    Source(String),
}
