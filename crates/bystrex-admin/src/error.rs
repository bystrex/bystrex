//! Admin errors. None of them crash the server: the handler shows an error page.

use bystrex_db::DbError;

#[derive(Debug, thiserror::Error)]
pub enum AdminError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("admin template: {0}")]
    Template(#[from] minijinja::Error),
    #[error("{0}")]
    Internal(String),
    #[error("page not found")]
    NotFound,
    #[error("access denied")]
    Forbidden,
    #[error("the form is outdated: reload the page and try again")]
    BadToken,
}
