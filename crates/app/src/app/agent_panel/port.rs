//! A way from the agents' tool threads to the app: the tools hold no handle
//! on the app, so each kind of request goes through a process-wide port the
//! app drains on its tick, and the port knows when an app last did.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use termide_agent_core::LockExt;

/// Requests of one kind on their way to the app.
pub(super) struct Port<T> {
    channel: OnceLock<(Sender<T>, Mutex<Receiver<T>>)>,
    /// When an app last took the requests.
    served: Mutex<Option<Instant>>,
}

impl<T> Port<T> {
    pub(super) const fn new() -> Self {
        Self {
            channel: OnceLock::new(),
            served: Mutex::new(None),
        }
    }

    fn channel(&self) -> &(Sender<T>, Mutex<Receiver<T>>) {
        self.channel.get_or_init(|| {
            let (sender, receiver) = mpsc::channel();
            (sender, Mutex::new(receiver))
        })
    }

    /// Whether an app has ever taken the requests.
    pub(super) fn served(&self) -> bool {
        self.served.lock_ok().is_some()
    }

    /// Whether an app took the requests within `within`.
    pub(super) fn served_within(&self, within: Duration) -> bool {
        self.served_at().is_some_and(|at| at.elapsed() <= within)
    }

    fn served_at(&self) -> Option<Instant> {
        *self.served.lock_ok()
    }

    /// Hand `request` on; false when the port is closed. Whether an app
    /// will take it is the caller's to check first.
    pub(super) fn send(&self, request: T) -> bool {
        self.channel().0.send(request).is_ok()
    }

    /// The requests sent since the last call, the app taking them now.
    pub(super) fn take(&self) -> Vec<T> {
        self.mark_served();
        self.channel().1.lock_ok().try_iter().collect()
    }

    /// Count an app as serving the port, as [`Port::take`] does.
    pub(super) fn mark_served(&self) {
        *self.served.lock_ok() = Some(Instant::now());
    }

    /// The next request, waiting up to `wait`, for a test that answers as an
    /// app would.
    #[cfg(test)]
    pub(super) fn recv_timeout(&self, wait: Duration) -> Result<T, RecvTimeoutError> {
        self.channel().1.lock_ok().recv_timeout(wait)
    }
}

/// Wait for the answer of a request sent on a port, checking `give_up` every
/// `tick`: an app answers by its own deadline, so this only guards against
/// one that went away or a caller that stopped waiting. `None` when it gave
/// up or the answer can no longer come.
pub(super) fn await_answer<A>(
    answer: &Receiver<A>,
    tick: Duration,
    mut give_up: impl FnMut() -> bool,
) -> Option<A> {
    loop {
        match answer.recv_timeout(tick) {
            Ok(result) => return Some(result),
            Err(RecvTimeoutError::Disconnected) => return None,
            Err(RecvTimeoutError::Timeout) if give_up() => return None,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_port_carries_requests_and_knows_when_it_was_served() {
        let port = Port::<u32>::new();
        assert!(!port.served());
        assert!(port.send(1) && port.send(2));
        assert_eq!(port.take(), vec![1, 2]);
        assert!(port.served() && port.served_within(Duration::from_secs(60)));
        assert!(port.take().is_empty());
    }

    #[test]
    fn waiting_gives_up_when_asked_or_when_the_answer_cannot_come() {
        let (reply, answer) = mpsc::channel::<u32>();
        reply.send(7).unwrap();
        let tick = Duration::from_millis(1);
        assert_eq!(await_answer(&answer, tick, || false), Some(7));
        assert_eq!(await_answer(&answer, tick, || true), None);
        drop(reply);
        assert_eq!(await_answer(&answer, tick, || false), None);
    }
}
