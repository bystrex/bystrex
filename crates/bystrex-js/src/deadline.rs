//! Plugin call deadline: interrupts infinite loops and long-running promises.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rquickjs::Runtime;

/// No deadline.
pub(crate) const NO_DEADLINE: u64 = u64::MAX;

/// Deadline of the current call, in microseconds since the thread started.
pub(crate) struct Deadline {
    pub start: Instant,
    pub at: Arc<AtomicU64>,
}

impl Deadline {
    pub fn set(&self, budget: Duration) {
        let at = self.start.elapsed().saturating_add(budget).as_micros();
        self.at
            .store(u64::try_from(at).unwrap_or(NO_DEADLINE), Ordering::Relaxed);
    }

    pub fn clear(&self) {
        self.at.store(NO_DEADLINE, Ordering::Relaxed);
    }

    /// Interrupt everything that is still running.
    pub fn expire(&self) {
        self.at.store(0, Ordering::Relaxed);
    }
}

pub(crate) fn deadline_passed(deadline: &Deadline) -> bool {
    u64::try_from(deadline.start.elapsed().as_micros()).unwrap_or(NO_DEADLINE)
        > deadline.at.load(Ordering::Relaxed)
}

/// Runs pending jobs (promises) while there are any.
pub(crate) fn drain(rt: &Runtime, deadline: &Deadline) -> Result<(), String> {
    loop {
        match rt.execute_pending_job() {
            Ok(true) => {}
            Ok(false) => return Ok(()),
            Err(_) if deadline_passed(deadline) => return Err("aborted on timeout".to_owned()),
            Err(error) => return Err(error.to_string()),
        }
    }
}
