#[derive(Debug, thiserror::Error)]
pub enum WebError {
    #[error(transparent)]
    Core(#[from] bystrex_core::CoreError),
    #[error(transparent)]
    Db(#[from] bystrex_db::DbError),
    #[error(transparent)]
    Search(#[from] bystrex_search::SearchError),
    #[error("plugin: {0}")]
    Plugin(String),
    #[error("request: {0}")]
    Request(String),
    #[error("server: {0}")]
    Io(#[from] std::io::Error),
}
