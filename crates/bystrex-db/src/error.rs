#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("database: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error(transparent)]
    Core(#[from] bystrex_core::CoreError),
    /// Database data diverges from the schema in a way only a human can fix.
    #[error("{0}")]
    Conflict(String),
    /// Invalid query argument: the caller gets an error and the server keeps running.
    #[error("{0}")]
    InvalidArgument(String),
    #[error("JSON in the database: {0}")]
    Json(#[from] serde_json::Error),
    #[error("file {path}: {source}")]
    Io {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
}
