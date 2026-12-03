//! A reading collected on a worker: the resource windows ask for it on the UI
//! thread, which must never wait on `lsof`, a full process scan or the
//! `statvfs` of a dead network mount.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The last reading of something slow to collect, and the worker collecting
/// the next one.
pub(crate) struct Collected<T> {
    slot: Arc<Mutex<Slot<T>>>,
    ttl: Duration,
    /// Shared by every reading of a monitor, bumped when one lands, so the
    /// window showing them knows to draw again.
    landed: Arc<AtomicU64>,
}

struct Slot<T> {
    value: Option<T>,
    /// When `value` was collected.
    at: Option<Instant>,
    /// A worker is collecting: no second one starts. A worker that never
    /// returns (a hung mount) leaves the last reading shown for good.
    collecting: bool,
}

impl<T: Clone + Send + 'static> Collected<T> {
    pub(crate) fn new(ttl: Duration, landed: Arc<AtomicU64>) -> Self {
        Self {
            slot: Arc::new(Mutex::new(Slot {
                value: None,
                at: None,
                collecting: false,
            })),
            ttl,
            landed,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Slot<T>> {
        self.slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The last reading, `None` before the first one lands. A reading older
    /// than the TTL, or none, sets a worker on `collect` and answers at
    /// once with what there is.
    pub(crate) fn get(&self, collect: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let mut slot = self.lock();
        let stale = slot.at.is_none_or(|at| at.elapsed() >= self.ttl);
        if stale && !slot.collecting {
            slot.collecting = true;
            let shared = Arc::clone(&self.slot);
            let landed = Arc::clone(&self.landed);
            let spawned = std::thread::Builder::new()
                .name("resource-collect".into())
                .spawn(move || {
                    let value = collect();
                    let mut slot = shared.lock().unwrap_or_else(|p| p.into_inner());
                    *slot = Slot {
                        value: Some(value),
                        at: Some(Instant::now()),
                        collecting: false,
                    };
                    drop(slot);
                    landed.fetch_add(1, Ordering::Relaxed);
                });
            if spawned.is_err() {
                slot.collecting = false;
            }
        }
        slot.value.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn wait_for(landed: &AtomicU64, count: u64) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while landed.load(Ordering::Relaxed) < count {
            assert!(Instant::now() < deadline, "the reading never landed");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_first_ask_answers_at_once_and_the_reading_lands_later() {
        let landed = Arc::new(AtomicU64::new(0));
        let collected = Collected::new(Duration::from_secs(60), Arc::clone(&landed));
        let (release, gate) = mpsc::channel::<()>();
        // The worker waits until released: the ask must not.
        assert_eq!(
            collected.get(move || {
                gate.recv().ok();
                7
            }),
            None
        );
        // A second ask while it runs starts nothing (this would panic).
        assert_eq!(collected.get(|| unreachable!()), None);
        release.send(()).unwrap();
        wait_for(&landed, 1);
        // Fresh: answered from the slot without collecting again.
        assert_eq!(collected.get(|| unreachable!()), Some(7));
    }

    #[test]
    fn a_stale_reading_is_shown_while_the_next_is_collected() {
        let landed = Arc::new(AtomicU64::new(0));
        let collected = Collected::new(Duration::ZERO, Arc::clone(&landed));
        assert_eq!(collected.get(|| 1), None);
        wait_for(&landed, 1);
        let (release, gate) = mpsc::channel::<()>();
        assert_eq!(
            collected.get(move || {
                gate.recv().ok();
                2
            }),
            Some(1)
        );
        release.send(()).unwrap();
        wait_for(&landed, 2);
        assert_eq!(collected.get(|| 3), Some(2));
    }
}
