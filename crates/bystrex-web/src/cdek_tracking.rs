//! Background reading of СДЭК parcel statuses: every parcel sent from the
//! admin and not yet delivered gets its waybill number and status read once
//! an hour. Only the parcel uuid goes to СДЭК; no buyer data is sent.

use std::sync::Weak;
use std::time::Duration;

use bystrex_db::sale::delivery;

use crate::state::Inner;

/// How often one parcel is asked about.
pub(crate) const EVERY_SECS: i64 = 3600;
const IDLE: Duration = Duration::from_secs(60);
const BATCH: i64 = 50;

/// Reads the statuses of parcels due for a check; returns how many it asked about.
pub(crate) async fn run_due(
    inner: &Inner,
    config: &bystrex_core::delivery::DeliveryConfig,
) -> usize {
    let Some(config) = config.cdek.as_ref() else {
        return 0;
    };
    let Some(cdek) = crate::shop::delivery::client(config) else {
        return 0;
    };
    let due = match delivery::awaiting(&inner.db, EVERY_SECS, BATCH).await {
        Ok(due) => due,
        Err(error) => {
            tracing::error!(%error, "СДЭК tracking: orders unavailable");
            return 0;
        }
    };
    for (order, uuid) in &due {
        let (number, status) = match cdek.order_status(uuid).await {
            Ok(t) => (t.number, t.status),
            Err(error) => {
                tracing::warn!(order, %error, "СДЭК tracking: status not read");
                (None, None)
            }
        };
        // Saving also stamps the check time, so a failing parcel waits an hour too.
        if let Err(error) =
            delivery::set_tracking(&inner.db, *order, number.as_deref(), status.as_deref()).await
        {
            tracing::error!(%error, "СДЭК tracking: could not save the status");
        }
    }
    due.len()
}

pub(crate) fn spawn(state: Weak<Inner>) {
    tokio::spawn(async move {
        loop {
            let Some(inner) = state.upgrade() else { return };
            let state = crate::state::AppState(inner);
            let config = state.site().await.project.config.delivery.clone();
            run_due(&state.0, &config).await;
            drop(state);
            tokio::time::sleep(IDLE).await;
        }
    });
}
