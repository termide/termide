//! What the status bar shows for the panel: the file or folder under the
//! cursor, or the changes as a whole.

use std::path::{Path, PathBuf};

use termide_core::{SegmentKind, StatusSegment};

use crate::tree;
use crate::types::{Section, Selection};
use crate::GitStatusPanel;

/// `+12 −3`, each count in its colour; nothing for no lines.
fn line_counts((added, deleted): (usize, usize)) -> Vec<StatusSegment> {
    if added + deleted == 0 {
        return Vec::new();
    }
    vec![
        StatusSegment::new(format!("+{added}"), SegmentKind::Success),
        StatusSegment::new(format!(" −{deleted}"), SegmentKind::Error),
    ]
}

/// What git calls a file's `status`, translated.
fn status_word(status: char) -> String {
    let t = termide_i18n::t();
    match status {
        'A' | 'C' => t.git_status_added(),
        'D' => t.git_status_deleted(),
        'R' => t.git_status_renamed(),
        '?' => t.git_status_untracked(),
        _ => t.git_status_modified(),
    }
}

impl GitStatusPanel {
    /// Lines added and deleted in `files` of one list, as last counted in the
    /// working copy shown.
    fn lines_in<'a>(
        &self,
        staged: bool,
        files: impl IntoIterator<Item = &'a PathBuf>,
    ) -> (usize, usize) {
        if self.work_dir().as_deref() != Some(self.line_stats.dir.as_path()) {
            return (0, 0);
        }
        let stats = if staged {
            &self.line_stats.staged
        } else {
            &self.line_stats.unstaged
        };
        files
            .into_iter()
            .filter_map(|path| stats.get(path))
            .fold((0, 0), |(added, deleted), file| {
                (added + file.additions, deleted + file.deletions)
            })
    }

    /// The body of [`termide_core::Panel::status_segments`].
    pub(crate) fn status_line(&self) -> Vec<StatusSegment> {
        let selection = match self.current_section {
            Section::Files => self.get_selection(),
            _ => None,
        };
        let details = match selection {
            Some(Selection::UnstagedFile(i)) => self
                .unstaged_files
                .get(i)
                .map(|file| self.file_line(false, &file.path, file.status)),
            Some(Selection::StagedFile(i)) => self
                .staged_files
                .get(i)
                .map(|file| self.file_line(true, &file.path, file.status)),
            Some(Selection::UnstagedDir(i)) => Some(self.folder_line(false, i)),
            Some(Selection::StagedDir(i)) => Some(self.folder_line(true, i)),
            Some(Selection::UnstagedHeader | Selection::StagedHeader) | None => None,
        };
        details.unwrap_or_else(|| self.summary_line())
    }

    fn file_line(&self, staged: bool, path: &PathBuf, status: char) -> Vec<StatusSegment> {
        StatusSegment::line([
            path_field(path),
            vec![StatusSegment::new(status_word(status), SegmentKind::Label)],
            line_counts(self.lines_in(staged, [path])),
        ])
    }

    fn folder_line(&self, staged: bool, index: usize) -> Vec<StatusSegment> {
        let tree = if staged {
            &self.staged.tree
        } else {
            &self.unstaged.tree
        };
        let files = tree::collect_files_under(tree, index);
        StatusSegment::line([
            path_field(&tree[index].full_path),
            StatusSegment::labelled(termide_i18n::t().status_files(), files.len().to_string()),
            line_counts(self.lines_in(staged, &files)),
        ])
    }

    /// With no file under the cursor: how much is changed and staged.
    fn summary_line(&self) -> Vec<StatusSegment> {
        let t = termide_i18n::t();
        let text =
            |text: &str| StatusSegment::line([vec![StatusSegment::new(text, SegmentKind::Value)]]);
        if self.repo_manager.current().is_none() {
            return text(t.git_no_repo());
        }
        if self.viewing_unchecked_branch() {
            return text(&t.git_branch_not_checked_out_fmt(
                self.ahead,
                self.behind,
                self.branch.as_deref().unwrap_or("HEAD"),
            ));
        }
        let unstaged = self.lines_in(false, self.unstaged_files.iter().map(|file| &file.path));
        let staged = self.lines_in(true, self.staged_files.iter().map(|file| &file.path));
        StatusSegment::line([
            StatusSegment::labelled(t.status_unstaged(), self.unstaged_files.len().to_string()),
            StatusSegment::labelled(t.status_staged(), self.staged_files.len().to_string()),
            line_counts((unstaged.0 + staged.0, unstaged.1 + staged.1)),
        ])
    }
}

fn path_field(path: &Path) -> Vec<StatusSegment> {
    vec![StatusSegment::new(
        path.display().to_string(),
        SegmentKind::Value,
    )]
}
