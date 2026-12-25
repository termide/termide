//! What a tool learns only after it answered: a language server still
//! checking the file an `edit` changed. The tool registers what is to come
//! with [`promise`] and puts the ticket in its result's details under
//! [`TICKET`]; [`LateResults`], one for a run, adds the text to the result of
//! a later call once it is there — any call, since the agent reads them all.

use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::agent::Hooks;
use crate::message::{ToolCall, ToolResultContent, ToolResultMessage};
use crate::LockExt;

/// The key of a result's details that holds the ticket. Another ticket of
/// the same `path` in the details takes its place.
pub const TICKET: &str = "late";

/// Whether what was promised has come.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Late {
    Pending,
    Ready(String),
    /// It will not come.
    Gone,
}

/// Asked at each later result until it is no longer [`Late::Pending`].
pub type LatePoll = Box<dyn FnMut() -> Late + Send>;

/// Promises no run has taken yet; more than a few are of runs without the
/// hook, and the oldest go.
const UNTAKEN_MAX: usize = 64;

static PROMISED: Mutex<(u64, BTreeMap<u64, LatePoll>)> = Mutex::new((0, BTreeMap::new()));

/// Register what is to come; the ticket for the result's details.
pub fn promise(poll: LatePoll) -> u64 {
    let mut promised = PROMISED.lock_ok();
    let (last, polls) = &mut *promised;
    *last += 1;
    polls.insert(*last, poll);
    if polls.len() > UNTAKEN_MAX {
        polls.pop_first();
    }
    *last
}

/// Adds what earlier calls promised to the results of later ones.
#[derive(Default)]
pub struct LateResults {
    waiting: Vec<(Option<String>, LatePoll)>,
}

impl LateResults {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl Hooks for LateResults {
    fn after_tool_call(
        &mut self,
        _call: &ToolCall,
        mut result: ToolResultMessage,
    ) -> ToolResultMessage {
        self.waiting.retain_mut(|(_, poll)| match poll() {
            Late::Pending => true,
            Late::Ready(text) => {
                result.content.push(ToolResultContent::Text {
                    text: format!("\n<system-reminder>\n{text}\n</system-reminder>"),
                });
                false
            }
            Late::Gone => false,
        });
        let details = result.details.as_ref();
        let ticket = details.and_then(|details| details[TICKET].as_u64());
        if let Some(poll) = ticket.and_then(|ticket| PROMISED.lock_ok().1.remove(&ticket)) {
            let path = details.and_then(|details| details["path"].as_str());
            let path = path.map(str::to_string);
            self.waiting
                .retain(|(other, _)| path.is_none() || *other != path);
            self.waiting.push((path, poll));
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::mpsc;

    fn promised(text: mpsc::Receiver<&'static str>) -> u64 {
        promise(Box::new(move || match text.try_recv() {
            Ok(text) => Late::Ready(text.into()),
            Err(mpsc::TryRecvError::Empty) => Late::Pending,
            Err(mpsc::TryRecvError::Disconnected) => Late::Gone,
        }))
    }

    fn result(hook: &mut LateResults, details: serde_json::Value) -> String {
        let call = ToolCall {
            id: "c".into(),
            name: "edit".into(),
            arguments: json!({}),
            extra_content: None,
        };
        hook.after_tool_call(
            &call,
            ToolResultMessage::text(&call, "out").with_details(details),
        )
        .plain_text()
    }

    /// What came is added once, to the result of the first call after it.
    #[test]
    fn a_promise_is_kept_in_a_later_result() {
        let mut hook = LateResults::new();
        let (tx, rx) = mpsc::channel();
        let ticket = promised(rx);
        assert_eq!(
            result(&mut hook, json!({ TICKET: ticket, "path": "/a" })),
            "out"
        );
        assert_eq!(result(&mut hook, json!({})), "out");
        tx.send("the errors").unwrap();
        let told = result(&mut hook, json!({}));
        assert!(told.contains("the errors"), "{told}");
        assert_eq!(result(&mut hook, json!({})), "out");
    }

    /// The next change of a file has the last word on it; another file's
    /// goes on, and one that will not come is let go.
    #[test]
    fn a_later_promise_for_the_same_file_takes_the_place_of_the_first() {
        let mut hook = LateResults::new();
        let mut senders = Vec::new();
        for path in ["/a", "/b", "/a", "/c"] {
            let (tx, rx) = mpsc::channel();
            let ticket = promised(rx);
            result(&mut hook, json!({ TICKET: ticket, "path": path }));
            senders.push(tx);
        }
        assert_eq!(hook.waiting.len(), 3);
        assert!(senders[0].send("stale").is_err());
        senders[1].send("of b").unwrap();
        senders[2].send("of a").unwrap();
        drop(senders);
        let told = result(&mut hook, json!({}));
        assert!(told.contains("of a") && told.contains("of b"), "{told}");
        assert!(hook.waiting.is_empty());
    }
}
