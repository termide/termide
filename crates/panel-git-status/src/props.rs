//! The file properties modal: the file's size and lines and its diff
//! stats are read on a worker — a whole read of the file and a `git diff`
//! — and the modal opens when they come, if the file is still selected.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Instant;

use termide_git as git;
use termide_modal::{ActionButton, ActiveModal, InfoActionModal};
use termide_state::PendingAction;
use termide_system_monitor::format_bytes;

use crate::types::Selection;
use crate::GitStatusPanel;

/// Past this size a file's lines are not counted: its size alone shows.
const LINE_COUNT_LIMIT: u64 = 32 * 1024 * 1024;

/// The properties of a file being read on a worker.
pub(crate) struct PropsFetch {
    /// What the status bar's busy indicator calls it.
    pub(crate) label: &'static str,
    pub(crate) started: Instant,
    repo_path: PathBuf,
    file_path: PathBuf,
    is_staged: bool,
    status: String,
    rx: Receiver<Facts>,
}

/// What the worker read of a file.
struct Facts {
    /// `None` when the file is gone.
    size: Option<u64>,
    /// `None` when not counted: gone, unreadable or too large.
    lines: Option<usize>,
    diff: git::DiffStats,
}

impl GitStatusPanel {
    /// Read the properties of `file_path` on a worker; the modal opens when
    /// they come. Dropped while a read runs.
    pub(crate) fn start_props(
        &mut self,
        repo_path: PathBuf,
        file_path: PathBuf,
        is_staged: bool,
        status: String,
    ) {
        if self.props.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (repo, file) = (repo_path.clone(), file_path.clone());
        std::thread::spawn(move || {
            let _ = tx.send(read_facts(&repo, &file, is_staged));
        });
        self.props = Some(PropsFetch {
            label: termide_i18n::t().busy_reading_file(),
            started: Instant::now(),
            repo_path,
            file_path,
            is_staged,
            status,
            rx,
        });
    }

    /// Open the properties modal if the read ended, unless another file is
    /// selected by now. Answers whether it ended.
    pub(crate) fn poll_props(&mut self) -> bool {
        let Some(fetch) = self.props.as_ref() else {
            return false;
        };
        let facts = match fetch.rx.try_recv() {
            Ok(facts) => Some(facts),
            Err(TryRecvError::Empty) => return false,
            // The worker panicked; the panic hook logged it.
            Err(TryRecvError::Disconnected) => None,
        };
        let Some(fetch) = self.props.take() else {
            return false;
        };
        let still_selected =
            self.selected_file() == Some((fetch.file_path.clone(), fetch.is_staged));
        if let (Some(facts), true) = (facts, still_selected) {
            self.modal_request = Some(props_modal(fetch, facts));
        }
        true
    }

    /// The selected file and whether it is on the staged side.
    fn selected_file(&self) -> Option<(PathBuf, bool)> {
        match self.get_selection()? {
            Selection::UnstagedFile(idx) => self
                .unstaged_files
                .get(idx)
                .map(|f| (PathBuf::from(&f.path), false)),
            Selection::StagedFile(idx) => self
                .staged_files
                .get(idx)
                .map(|f| (PathBuf::from(&f.path), true)),
            _ => None,
        }
    }
}

fn read_facts(repo: &Path, file: &Path, is_staged: bool) -> Facts {
    let full = repo.join(file);
    let size = std::fs::metadata(&full).ok().map(|m| m.len());
    let lines = size
        .filter(|&size| size <= LINE_COUNT_LIMIT)
        .and_then(|_| count_lines(&full).ok());
    Facts {
        size,
        lines,
        diff: git::get_file_diff_stats(repo, file, is_staged),
    }
}

/// The lines of the file at `path` as `str::lines` counts them, read a
/// block at a time rather than whole.
fn count_lines(path: &Path) -> std::io::Result<usize> {
    let mut file = std::fs::File::open(path)?;
    let mut buf = vec![0u8; 64 * 1024];
    let (mut lines, mut last) = (0, b'\n');
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        lines += buf[..n].iter().filter(|&&b| b == b'\n').count();
        last = buf[n - 1];
    }
    // A last line without its newline counts too.
    Ok(lines + usize::from(last != b'\n'))
}

fn props_modal(fetch: PropsFetch, facts: Facts) -> (PendingAction, ActiveModal) {
    let t = termide_i18n::t();
    let size_info = match (facts.size, facts.lines) {
        (Some(size), Some(lines)) => format!("{} ({} LOC)", format_bytes(size), lines),
        (Some(size), None) => format_bytes(size),
        (None, _) => t.git_props_deleted().to_string(),
    };
    let diff_info = format!("+{} -{}", facts.diff.additions, facts.diff.deletions);
    let data = vec![
        (
            t.git_props_path().to_string(),
            fetch.file_path.display().to_string(),
        ),
        (t.git_props_size().to_string(), size_info),
        (t.git_props_status().to_string(), fetch.status),
        (t.git_props_diff().to_string(), diff_info),
    ];

    // Edit only for a file that is there; Diff and Revert for all.
    let mut buttons = Vec::new();
    if facts.size.is_some() {
        buttons.push(ActionButton::new(t.git_action_edit(), "edit"));
    }
    buttons.push(ActionButton::new(t.git_action_diff(), "diff"));
    buttons.push(ActionButton::new(t.git_action_revert(), "revert"));
    buttons.push(ActionButton::new(t.git_action_close(), "close"));
    // Close is selected by default.
    let selected_button = buttons.len().saturating_sub(1);

    let modal = InfoActionModal::new(t.git_file_properties_title().to_string(), data, buttons)
        .with_selected_button(selected_button);
    (
        PendingAction::GitFileAction {
            file_path: fetch.file_path,
            repo_path: fetch.repo_path,
            is_staged: fetch.is_staged,
        },
        ActiveModal::InfoAction(Box::new(modal)),
    )
}

#[cfg(test)]
mod tests {
    use super::count_lines;

    #[test]
    fn lines_are_counted_as_str_lines_counts_them() {
        let dir = tempfile::tempdir().unwrap();
        for text in ["", "a", "a\n", "a\nb", "a\nb\n", "\n\n", "a\r\nb\r\n"] {
            let path = dir.path().join("f");
            std::fs::write(&path, text).unwrap();
            assert_eq!(
                count_lines(&path).unwrap(),
                text.lines().count(),
                "{text:?}"
            );
        }
    }
}
