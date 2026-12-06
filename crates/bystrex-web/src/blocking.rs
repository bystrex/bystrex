//! Running a template render, which may wait for the database through
//! `Handle::block_on`, off the async scheduler.

use std::panic::{catch_unwind, AssertUnwindSafe};

/// Runs `job` where it may block. On the multi-threaded runtime the current
/// worker thread runs it ([`tokio::task::block_in_place`]): no hand-off to
/// another thread and back, which costs more than a short render. Elsewhere
/// (a single-threaded test runtime) it goes to the blocking pool. A panic
/// comes back as an error, as from `spawn_blocking`.
pub(crate) async fn run<T, F>(job: F) -> Result<T, String>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    let flavor = tokio::runtime::Handle::current().runtime_flavor();
    if flavor == tokio::runtime::RuntimeFlavor::MultiThread {
        return tokio::task::block_in_place(|| catch_unwind(AssertUnwindSafe(job)))
            .map_err(|_| "the render panicked".to_owned());
    }
    tokio::task::spawn_blocking(job)
        .await
        .map_err(|e| e.to_string())
}
