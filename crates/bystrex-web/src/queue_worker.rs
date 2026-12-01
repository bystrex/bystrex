//! The `after:*` event queue worker: takes events from the database and hands
//! them to the bus. An event that was not run stays in the database and is retried,
//! including after a process restart.

use std::sync::Weak;
use std::time::Duration;

use bystrex_db::queue;

use crate::state::Inner;

/// How often to check the queue without a new event signal.
const IDLE: Duration = Duration::from_secs(2);
/// Events per pass.
const BATCH: u32 = 50;

pub(crate) fn spawn(state: Weak<Inner>) {
    tokio::spawn(async move {
        loop {
            let Some(inner) = state.upgrade() else { return };
            let notify = inner.queue_notify.clone();
            run_due(&inner).await;
            drop(inner);
            tokio::select! {
                () = notify.notified() => {}
                () = tokio::time::sleep(IDLE) => {}
            }
        }
    });
}

/// Runs events that are due; returns how many were processed.
pub(crate) async fn run_due(inner: &Inner) -> usize {
    let due = match queue::due(&inner.db, BATCH).await {
        Ok(due) => due,
        Err(error) => {
            tracing::error!(%error, "event queue unavailable");
            return 0;
        }
    };
    for event in &due {
        let result = inner.bus.run_after(&event.name, event.data()).await;
        let saved = match result {
            Ok(()) => queue::done(&inner.db, event.id).await,
            Err(error) => {
                tracing::warn!(event = %event.name, attempt = event.attempts + 1, %error,
                    "the event handler did not run, will retry");
                queue::retry(&inner.db, event.id, &error).await
            }
        };
        if let Err(error) = saved {
            tracing::error!(%error, "event queue: could not save the result");
        }
    }
    due.len()
}
