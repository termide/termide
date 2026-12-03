//! The review of an agent's changes (see `termide_git::Review`): the diff
//! is the working tree's difference from what the user kept so far. The
//! staging keys act on it instead: `Space` keeps what the cursor stands for,
//! the discard key rejects it — the file goes back there, and the agent
//! hears of it with its next request — and the undo key takes the last
//! rejection back. Staging or committing a change elsewhere keeps it too.

use std::path::PathBuf;

use termide_core::{ConfirmAction, PanelEvent};
use termide_git::{self as git, Rejected};

use crate::op::Apply;
use crate::stage::{error_text, first_line, Target};
use crate::GitDiffPanel;

/// The answers `PanelCommand::Confirmed` brings back.
pub(crate) const REJECT_ACTION: &str = "git-diff:reject";
pub(crate) const REJECT_ALL_ACTION: &str = "git-diff:reject-all";

/// What a panel reviewing an agent's changes keeps of the review.
pub(crate) struct ReviewMode {
    /// The agent session whose changes are reviewed.
    pub(crate) session: String,
    /// Files both the user and the agent edited.
    pub(crate) both: Vec<String>,
    /// The last rejection, for the undo key.
    last_reject: Option<Rejected>,
    /// A rejection waiting for the user's confirmation.
    pending_reject: Option<Target>,
}

impl GitDiffPanel {
    /// A panel reviewing the changes the agent of `session` made in the
    /// repository at `repo_path`.
    pub fn new_for_review(repo_path: PathBuf, session: String) -> Self {
        let mut panel = Self::blank(repo_path, None, None, false, None);
        panel.review = Some(ReviewMode {
            session,
            both: Vec::new(),
            last_reject: None,
            pending_reject: None,
        });
        panel.refresh();
        panel
    }

    /// The agent session whose changes the panel reviews, if it does.
    pub fn review_session(&self) -> Option<&str> {
        self.review.as_ref().map(|review| review.session.as_str())
    }

    /// Whether both the user and the agent edited `path`.
    pub(crate) fn edited_by_both(&self, path: &str) -> bool {
        self.review
            .as_ref()
            .is_some_and(|review| review.both.iter().any(|p| p == path))
    }

    /// Run `work` on the panel's review, on a worker, as the operation
    /// `label`; `work` answers what to apply when it lands. Answers whether
    /// it started.
    fn on_review(
        &mut self,
        label: &'static str,
        work: impl FnOnce(&git::Review) -> Apply + Send + 'static,
    ) -> bool {
        let Some(session) = self.review.as_ref().map(|r| r.session.clone()) else {
            return false;
        };
        let repo = self.repo_path.clone();
        let started = self.start_op(label, move || match git::Review::open(&repo, &session) {
            Some(review) => work(&review),
            None => Box::new(|_: &mut GitDiffPanel| {}),
        });
        if started {
            self.anchor = None;
        }
        started
    }

    /// Keep what the cursor stands for.
    pub(crate) fn keep(&mut self) -> Vec<PanelEvent> {
        let Some(target) = self.target() else {
            return vec![];
        };
        self.on_review(termide_i18n::t().busy_keeping(), move |review| {
            let message = review
                .keep(&target.path, target.part.as_ref())
                .err()
                .map(|e| error_text(&e));
            Box::new(move |panel: &mut GitDiffPanel| panel.status_message = message)
        });
        vec![PanelEvent::NeedsRedraw]
    }

    /// Reject what the cursor stands for; in a file the user edited too,
    /// whose own edits may go with it, only once they confirm.
    pub(crate) fn ask_reject(&mut self) -> Vec<PanelEvent> {
        if self.op_running() {
            return vec![];
        }
        let Some(target) = self.target() else {
            return vec![];
        };
        let path = target.path.to_string_lossy().into_owned();
        if !self.edited_by_both(&path) {
            self.reject(target);
            return vec![PanelEvent::NeedsRedraw];
        }
        if let Some(review) = self.review.as_mut() {
            review.pending_reject = Some(target);
        }
        vec![PanelEvent::ShowConfirm {
            message: termide_i18n::t().git_diff_reject_both_confirm_fmt(&path),
            on_confirm: ConfirmAction::Custom(REJECT_ACTION.to_string()),
        }]
    }

    /// The rejection the user confirmed.
    pub(crate) fn confirmed_reject(&mut self) {
        let pending = self.review.as_mut().and_then(|r| r.pending_reject.take());
        if let Some(target) = pending {
            self.reject(target);
        }
    }

    fn reject(&mut self, target: Target) {
        self.on_review(termide_i18n::t().busy_rejecting(), move |review| {
            let result = review.reject(&target.path, target.part.as_ref());
            Box::new(move |panel: &mut GitDiffPanel| {
                panel.status_message = result.as_ref().err().map(error_text);
                if let (Ok(rejected), Some(mode)) = (result, panel.review.as_mut()) {
                    mode.last_reject = Some(rejected);
                }
            })
        });
    }

    /// Take the last rejection back.
    pub(crate) fn undo_reject(&mut self) -> Vec<PanelEvent> {
        if self.op_running() {
            return vec![];
        }
        let Some(rejected) = self.review.as_mut().and_then(|r| r.last_reject.take()) else {
            self.status_message = Some(termide_i18n::t().git_diff_nothing_to_undo().to_string());
            return vec![];
        };
        self.on_review(termide_i18n::t().busy_restoring(), move |review| {
            let message = match review.undo_reject(&rejected) {
                Ok(()) => termide_i18n::t().git_diff_restored_fmt(&rejected.path.to_string_lossy()),
                Err(error) => first_line(&error),
            };
            Box::new(move |panel: &mut GitDiffPanel| panel.status_message = Some(message))
        });
        vec![PanelEvent::NeedsRedraw]
    }

    /// Keep everything that waits.
    pub(crate) fn keep_all(&mut self) -> Vec<PanelEvent> {
        self.on_review(termide_i18n::t().busy_keeping(), |review| {
            let message = review.keep_all().err().map(|e| first_line(&e));
            Box::new(move |panel: &mut GitDiffPanel| panel.status_message = message)
        });
        vec![PanelEvent::NeedsRedraw]
    }

    /// Ask before rejecting everything that waits.
    pub(crate) fn ask_reject_all(&mut self) -> Vec<PanelEvent> {
        if self.diffs.is_empty() || self.op_running() {
            return vec![];
        }
        vec![PanelEvent::ShowConfirm {
            message: termide_i18n::t().git_diff_reject_all_confirm().to_string(),
            on_confirm: ConfirmAction::Custom(REJECT_ALL_ACTION.to_string()),
        }]
    }

    /// The rejection of everything the user confirmed; files they edited
    /// too stay as they are.
    pub(crate) fn confirmed_reject_all(&mut self) {
        self.on_review(termide_i18n::t().busy_rejecting(), |review| {
            let message = match review.reject_all() {
                Ok(skipped) if skipped.is_empty() => None,
                Ok(skipped) => {
                    Some(termide_i18n::t().git_diff_reject_all_skipped_fmt(skipped.len()))
                }
                Err(error) => Some(first_line(&error)),
            };
            Box::new(move |panel: &mut GitDiffPanel| {
                panel.status_message = message;
                if let Some(mode) = panel.review.as_mut() {
                    mode.last_reject = None;
                }
            })
        });
    }
}

#[cfg(test)]
mod tests;
