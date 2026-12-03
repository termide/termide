//! Commit actions: info modal, open-in-browser, view-diff, and modal handoff.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Instant;

use termide_core::PanelEvent;
use termide_git::{self as git};
use termide_modal::{ActiveModal, InfoModal, ModalValue, SegmentStyle, StyledSegment};
use termide_state::PendingAction;

use crate::GitLogPanel;

/// What the panel asked git of a commit, on a worker: its details for the
/// info modal (three `git show`), or its web URL.
pub(crate) struct CommitFetch {
    /// What the status bar's busy indicator calls it.
    pub(crate) label: &'static str,
    pub(crate) started: Instant,
    /// The commit asked about, to drop the answer if the panel moved on.
    repo: PathBuf,
    hash: String,
    rx: Receiver<Fetched>,
}

/// A fetch's answer.
pub(crate) enum Fetched {
    Details(Option<git::CommitDetails>),
    WebUrl(Option<String>),
}

impl GitLogPanel {
    /// Take pending modal request (called by the app via PanelExt).
    pub fn take_modal_request(&mut self) -> Option<(PendingAction, ActiveModal)> {
        self.modal_request.take()
    }

    /// The selected commit's repository and hash, when it is a commit.
    fn selected_target(&self) -> Option<(PathBuf, String)> {
        let commit = self.selected_commit()?;
        if commit.hash.is_empty() {
            return None;
        }
        let repo = self.repo_manager.current()?;
        Some((repo.to_path_buf(), commit.hash.clone()))
    }

    /// Read the selected commit's details on a worker; its info modal opens
    /// when they come, if the panel is still on that commit.
    pub(crate) fn show_commit_info(&mut self) {
        self.fetch(|repo, hash| Fetched::Details(git::get_commit_details(repo, hash)));
    }

    /// Run `work` for the selected commit on a worker, unless a fetch runs.
    fn fetch(&mut self, work: impl FnOnce(&Path, &str) -> Fetched + Send + 'static) {
        if self.fetch.is_some() {
            return;
        }
        let Some((repo, hash)) = self.selected_target() else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let (worker_repo, worker_hash) = (repo.clone(), hash.clone());
        std::thread::spawn(move || {
            let _ = tx.send(work(&worker_repo, &worker_hash));
        });
        self.fetch = Some(CommitFetch {
            label: termide_i18n::t().busy_reading_commit(),
            started: Instant::now(),
            repo,
            hash,
            rx,
        });
    }

    /// Act on the fetch if it ended: open the info modal or the browser,
    /// unless the panel moved to another commit or repository meanwhile.
    pub(crate) fn poll_fetch(&mut self) -> Option<Vec<PanelEvent>> {
        let fetch = self.fetch.as_ref()?;
        let fetched = match fetch.rx.try_recv() {
            Ok(fetched) => Some(fetched),
            Err(TryRecvError::Empty) => return None,
            // The worker panicked; the panic hook logged it.
            Err(TryRecvError::Disconnected) => None,
        };
        let fetch = self.fetch.take()?;
        let still_there = self.selected_target() == Some((fetch.repo, fetch.hash));
        let mut events = vec![PanelEvent::NeedsRedraw];
        match fetched {
            Some(_) if !still_there => {}
            Some(Fetched::Details(Some(details))) => {
                self.modal_request = Some((
                    PendingAction::VfsMessage,
                    ActiveModal::Info(Box::new(commit_info_modal(details))),
                ));
            }
            Some(Fetched::WebUrl(Some(url))) => {
                events.push(PanelEvent::OpenExternal(PathBuf::from(url)));
            }
            Some(Fetched::WebUrl(None)) => {
                self.status_message = Some(termide_i18n::t().git_no_remote_url().to_string());
            }
            Some(Fetched::Details(None)) | None => {}
        }
        Some(events)
    }
}

/// The info modal of a commit.
fn commit_info_modal(details: git::CommitDetails) -> InfoModal {
    let t = termide_i18n::t();
    let short_hash = if details.hash.len() > 8 {
        &details.hash[..8]
    } else {
        &details.hash
    };
    let title = t.git_commit_info_title(short_hash);

    // Build colored file status segments (only non-zero counts)
    let mut file_segments = Vec::new();
    if details.files_modified > 0 {
        file_segments.push(StyledSegment {
            text: details.files_modified.to_string(),
            style: SegmentStyle::Warning,
        });
        file_segments.push(StyledSegment {
            text: format!(" {}", t.git_commit_files_modified()),
            style: SegmentStyle::Default,
        });
    }
    if details.files_added > 0 {
        if !file_segments.is_empty() {
            file_segments.push(StyledSegment {
                text: "  ".to_string(),
                style: SegmentStyle::Default,
            });
        }
        file_segments.push(StyledSegment {
            text: details.files_added.to_string(),
            style: SegmentStyle::Success,
        });
        file_segments.push(StyledSegment {
            text: format!(" {}", t.git_commit_files_added()),
            style: SegmentStyle::Default,
        });
    }
    if details.files_deleted > 0 {
        if !file_segments.is_empty() {
            file_segments.push(StyledSegment {
                text: "  ".to_string(),
                style: SegmentStyle::Default,
            });
        }
        file_segments.push(StyledSegment {
            text: details.files_deleted.to_string(),
            style: SegmentStyle::Error,
        });
        file_segments.push(StyledSegment {
            text: format!(" {}", t.git_commit_files_deleted()),
            style: SegmentStyle::Default,
        });
    }
    // Fallback if all zero
    if file_segments.is_empty() {
        file_segments.push(StyledSegment {
            text: "0".to_string(),
            style: SegmentStyle::Disabled,
        });
    }

    // Build colored lines segments (+N green, -N red)
    let lines_segments = vec![
        StyledSegment {
            text: format!("+{}", details.insertions),
            style: SegmentStyle::Success,
        },
        StyledSegment {
            text: " / ".to_string(),
            style: SegmentStyle::Default,
        },
        StyledSegment {
            text: format!("-{}", details.deletions),
            style: SegmentStyle::Error,
        },
    ];

    let data = vec![
        (
            t.git_commit_author().to_string(),
            ModalValue::Text(details.author),
        ),
        (
            t.git_commit_date().to_string(),
            ModalValue::Text(details.date),
        ),
        (
            t.git_commit_message().to_string(),
            ModalValue::Text(details.message),
        ),
        (
            t.git_commit_files().to_string(),
            ModalValue::Segments(file_segments),
        ),
        (
            t.git_commit_lines().to_string(),
            ModalValue::Segments(lines_segments),
        ),
    ];

    InfoModal::new_rich(title, data)
}

impl GitLogPanel {
    /// Open the selected commit in the browser via its remote's URL, or
    /// say there is none; the URL is worked out on a worker.
    pub(crate) fn open_commit_external(&mut self) -> Vec<PanelEvent> {
        self.fetch(|repo, hash| Fetched::WebUrl(git::get_commit_web_url(repo, hash)));
        vec![]
    }

    /// View diff for selected commit
    pub(crate) fn view_diff(&mut self) -> Vec<PanelEvent> {
        let Some(commit) = self.selected_commit() else {
            return vec![];
        };
        if commit.hash.is_empty() {
            return vec![];
        }

        let Some(repo) = self.repo_manager.current() else {
            return vec![];
        };

        // Open Git Diff panel for this commit
        vec![PanelEvent::OpenGitDiff {
            repo_path: repo.to_path_buf(),
            commit_hash: Some(commit.hash.clone()),
            file_path: None,
        }]
    }
}

#[cfg(test)]
mod tests {
    use termide_core::Panel;

    use crate::refresh::tests::{idle, panel, repo, settle};

    #[test]
    fn commit_info_is_read_on_a_worker_and_opens_when_it_lands() {
        let dir = repo(3);
        let mut panel = panel(dir.path());
        settle(&mut panel, |p| idle(p) && p.log.is_some());

        panel.show_commit_info();
        assert_eq!(
            panel.busy().map(|(label, _)| label),
            Some(termide_i18n::t().busy_reading_commit())
        );
        assert!(panel.modal_request.is_none(), "not before git answers");
        settle(&mut panel, |p| p.fetch.is_none());
        assert!(panel.busy().is_none());
        assert!(panel.take_modal_request().is_some());
    }

    #[test]
    fn commit_info_is_dropped_when_the_selection_moved_meanwhile() {
        let dir = repo(3);
        let mut panel = panel(dir.path());
        settle(&mut panel, |p| idle(p) && p.log.is_some());

        panel.show_commit_info();
        panel.move_down();
        settle(&mut panel, |p| p.fetch.is_none());
        assert!(panel.take_modal_request().is_none());
    }
}
