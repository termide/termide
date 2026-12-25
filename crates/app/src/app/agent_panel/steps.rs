//! The step limit of a delegated run: the count of its model calls, and what
//! the delegate is told of it so that it ends with an answer.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use termide_agent_core::{
    ChainedHooks, ContextNote, Hooks, ToolCall, ToolResultContent, ToolResultMessage,
};

/// How many steps before its limit a delegate is told to wrap up; a quarter
/// of the limit when that is less.
const WRAP_UP_STEPS: usize = 10;

/// The model calls a delegated run may take and has taken. Clones share the
/// count.
#[derive(Clone, Debug)]
pub(super) struct StepBudget {
    max: usize,
    taken: Arc<AtomicUsize>,
}

impl StepBudget {
    pub(super) fn new(max: usize) -> Self {
        Self {
            max,
            taken: Arc::default(),
        }
    }

    pub(super) fn max(&self) -> usize {
        self.max
    }

    /// Count one model call.
    pub(super) fn take(&self) {
        self.taken.fetch_add(1, Ordering::AcqRel);
    }

    /// Whether the run took more calls than it may.
    pub(super) fn is_over(&self) -> bool {
        self.taken.load(Ordering::Acquire) > self.max
    }

    /// `task` with the limit named after it: every delegate reads its task,
    /// an external agent on a system prompt of its own included.
    pub(super) fn task_text(&self, task: &str) -> String {
        format!(
            "{task}\n\n(You have up to {} steps, a step being one reply of yours with the tool \
             calls in it; then you are stopped. If the task asks for a written result, save it \
             as you go rather than at the end.)",
            self.max
        )
    }

    /// The steps not yet begun.
    fn ahead(&self) -> usize {
        self.max.saturating_sub(self.taken.load(Ordering::Acquire))
    }

    /// What the delegate is told once few steps are left, the one it reads
    /// this in included.
    fn note(&self, left: usize) -> Option<String> {
        if left > WRAP_UP_STEPS.min(self.max / 4) {
            return None;
        }
        Some(if left <= 1 {
            "This is your last step before you are stopped. Call no more tools: answer now with \
             what is done and what remains."
                .to_string()
        } else {
            format!(
                "{left} steps are left before you are stopped. Start nothing new: save what you \
                 have, then answer with what is done and what remains."
            )
        })
    }

    /// The note as termide's own loop takes it: current at each model call,
    /// never in the transcript. The loop counts a step before it asks for
    /// the note, so the step under way is added back.
    pub(super) fn context_note(&self) -> ContextNote {
        let steps = self.clone();
        Arc::new(move |_| steps.note(steps.ahead() + 1))
    }

    /// `chain` with the note added to tool results: an external agent makes
    /// its model calls itself, and the results of termide's tools are what
    /// it reads of termide's during a turn.
    pub(super) fn noted_in_results(&self, mut chain: Vec<Box<dyn Hooks>>) -> ChainedHooks {
        chain.push(Box::new(StepNotes(self.clone())));
        ChainedHooks::new(chain)
    }
}

struct StepNotes(StepBudget);

impl Hooks for StepNotes {
    fn after_tool_call(
        &mut self,
        _call: &ToolCall,
        mut result: ToolResultMessage,
    ) -> ToolResultMessage {
        if let Some(note) = self.0.note(self.0.ahead()) {
            result.content.push(ToolResultContent::Text {
                text: format!("\n<system-reminder>\n{note}\n</system-reminder>"),
            });
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_note_comes_near_the_limit_and_ends_on_the_last_step() {
        let steps = StepBudget::new(100);
        let note = steps.context_note();
        for _ in 0..90 {
            steps.take();
        }
        assert_eq!(note(None), None);
        steps.take();
        assert!(note(None).unwrap().starts_with("10 steps are left"));
        for _ in 0..9 {
            steps.take();
        }
        assert!(note(None).unwrap().starts_with("This is your last step"));
        assert!(!steps.is_over());
        steps.take();
        assert!(steps.is_over());
    }

    #[test]
    fn a_short_limit_is_not_all_warnings() {
        let steps = StepBudget::new(8);
        let note = steps.context_note();
        for _ in 0..6 {
            steps.take();
        }
        assert_eq!(note(None), None);
        steps.take();
        assert!(note(None).unwrap().starts_with("2 steps are left"));
    }

    #[test]
    fn an_external_agent_reads_the_note_in_a_tool_result() {
        let steps = StepBudget::new(4);
        let mut hooks = steps.noted_in_results(Vec::new());
        let call = ToolCall {
            id: "c1".into(),
            name: "read".into(),
            arguments: serde_json::json!({}),
            extra_content: None,
        };
        let mut result = || {
            hooks
                .after_tool_call(&call, ToolResultMessage::text(&call, "out"))
                .plain_text()
        };
        assert_eq!(result(), "out");
        for _ in 0..3 {
            steps.take();
        }
        let noted = result();
        assert!(noted.starts_with("out"), "{noted}");
        assert!(noted.contains("This is your last step"), "{noted}");
    }
}
