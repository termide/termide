//! Git operations and button actions for Git Status Panel.

use std::path::{Path, PathBuf};

use termide_core::{GitOperationType, PanelEvent};
use termide_git as git;
use termide_modal::{ActionButton, ActiveModal, InfoActionModal};
use termide_state::PendingAction;
use termide_system_monitor::format_bytes;

use crate::types::{Button, GitOp, GitOpDone, Section, Selection};
use crate::GitStatusPanel;

impl GitStatusPanel {
    /// Initiate revert action with confirmation modal (Backspace/Delete shortcut)
    pub(crate) fn initiate_revert(&mut self) -> Vec<PanelEvent> {
        let t = termide_i18n::t();

        // Get selected file path (staged or unstaged)
        let (is_staged, file_path) = match self.get_selection() {
            Some(Selection::UnstagedFile(idx)) => {
                if let Some(file) = self.unstaged_files.get(idx) {
                    (false, PathBuf::from(&file.path))
                } else {
                    return vec![];
                }
            }
            Some(Selection::StagedFile(idx)) => {
                if let Some(file) = self.staged_files.get(idx) {
                    (true, PathBuf::from(&file.path))
                } else {
                    return vec![];
                }
            }
            _ => return vec![], // Headers, directories, or nothing selected
        };

        let Some(repo_path) = self.work_dir() else {
            return vec![];
        };

        // Show confirmation modal
        let confirm_msg = format!("{}\n\n{}", file_path.display(), t.git_revert_confirm());
        let modal = termide_modal::ConfirmModal::new(t.git_action_revert(), &confirm_msg);

        self.modal_request = Some((
            PendingAction::GitRevertFile {
                file_path,
                repo_path,
                is_staged,
            },
            ActiveModal::Confirm(Box::new(modal)),
        ));

        vec![]
    }

    /// Initiate revert ALL changes with confirmation modal
    pub(crate) fn initiate_revert_all(&mut self) -> Vec<PanelEvent> {
        let t = termide_i18n::t();

        let Some(repo_path) = self.work_dir() else {
            return vec![];
        };

        if self.unstaged_files.is_empty() && self.staged_files.is_empty() {
            return vec![];
        }

        let modal =
            termide_modal::ConfirmModal::new(t.git_action_revert(), t.git_revert_all_confirm());

        self.modal_request = Some((
            PendingAction::GitRevertAll { repo_path },
            ActiveModal::Confirm(Box::new(modal)),
        ));

        vec![]
    }

    /// Open selected file in editor (F3/F4 shortcut)
    pub(crate) fn open_file(&mut self, _force_edit: bool) -> Vec<PanelEvent> {
        // Get selected file path (staged or unstaged)
        let file_path = match self.get_selection() {
            Some(Selection::UnstagedFile(idx)) => self
                .unstaged_files
                .get(idx)
                .map(|file| PathBuf::from(&file.path)),
            Some(Selection::StagedFile(idx)) => self
                .staged_files
                .get(idx)
                .map(|file| PathBuf::from(&file.path)),
            _ => None, // Headers, directories, or nothing selected
        };

        let Some(file_path) = file_path else {
            return vec![];
        };

        let Some(repo_path) = self.work_dir() else {
            return vec![];
        };

        let full_path = repo_path.join(&file_path);

        // Use OpenFile event (same as file manager)
        vec![PanelEvent::OpenFile(full_path)]
    }
}

impl GitStatusPanel {
    /// Run a git file operation on a worker, reported when it ends. While
    /// one runs, another press is dropped rather than queued.
    pub(crate) fn execute_git_op<F>(
        &mut self,
        files: Vec<PathBuf>,
        op: F,
        action: &str,
        label: &'static str,
    ) where
        F: FnOnce(&Path, &[PathBuf]) -> Result<(), String> + Send + 'static,
    {
        if files.is_empty() || self.git_op.is_some() {
            return;
        }
        let Some(repo) = self.work_dir() else {
            return;
        };
        let count = files.len();
        self.start_git_op(
            label,
            move || op(&repo, &files),
            GitOpDone::Files {
                action: action.to_string(),
                count,
            },
        );
    }

    /// Run `work` on a worker as the panel's git operation, `done` saying
    /// how its end is reported.
    fn start_git_op(
        &mut self,
        label: &'static str,
        work: impl FnOnce() -> Result<(), String> + Send + 'static,
        done: GitOpDone,
    ) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(work());
        });
        self.git_op = Some(GitOp {
            label,
            started: std::time::Instant::now(),
            rx,
            done,
        });
    }

    /// Report the panel's git operation if it ended. Answers whether it did.
    pub(crate) fn poll_git_op(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
        let Some(op) = self.git_op.as_ref() else {
            return false;
        };
        let result = match op.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err(String::new()),
        };
        let Some(op) = self.git_op.take() else {
            return false;
        };
        let t = termide_i18n::t();
        match (op.done, result) {
            (GitOpDone::Files { action, count }, Ok(())) => {
                self.status_message = Some((t.git_action_files_fmt(&action, count), false));
                self.refresh();
            }
            (GitOpDone::Files { action, .. }, Err(e)) => {
                self.status_message = Some((t.git_action_error_fmt(&action, &e), true));
            }
            (GitOpDone::Checkout { name }, Ok(())) => {
                self.status_message = Some((t.git_switched_to_fmt(&name), false));
                if self.viewed.as_deref() == Some(name.as_str()) {
                    self.viewed = None;
                    self.selected_button = 0;
                }
                self.refresh();
            }
            (GitOpDone::Checkout { .. }, Err(e)) => {
                self.status_message = Some((t.git_checkout_error_fmt(&e), true));
            }
        }
        true
    }

    /// Execute stage action
    pub(crate) fn do_stage(&mut self) {
        let files = self.get_selected_files(false);
        let t = termide_i18n::t();
        self.execute_git_op(
            files,
            git::stage_files,
            t.git_staged_header(),
            t.busy_staging(),
        );
    }

    /// Execute unstage action
    pub(crate) fn do_unstage(&mut self) {
        let files = self.get_selected_files(true);
        let t = termide_i18n::t();
        self.execute_git_op(
            files,
            git::unstage_files,
            t.git_unstaged_header(),
            t.busy_unstaging(),
        );
    }

    /// Stage all unstaged files
    pub(crate) fn do_stage_all(&mut self) {
        let files: Vec<PathBuf> = self.unstaged_files.iter().map(|f| f.path.clone()).collect();
        let t = termide_i18n::t();
        self.execute_git_op(
            files,
            git::stage_files,
            t.git_staged_header(),
            t.busy_staging(),
        );
    }

    /// Unstage all staged files
    pub(crate) fn do_unstage_all(&mut self) {
        let files: Vec<PathBuf> = self.staged_files.iter().map(|f| f.path.clone()).collect();
        let t = termide_i18n::t();
        self.execute_git_op(
            files,
            git::unstage_files,
            t.git_unstaged_header(),
            t.busy_unstaging(),
        );
    }

    /// Show file properties modal with Edit/Diff/Revert actions
    pub(crate) fn show_file_properties(&mut self) -> Vec<PanelEvent> {
        let t = termide_i18n::t();

        let (is_staged, idx) = match self.get_selection() {
            Some(Selection::UnstagedFile(idx)) => (false, idx),
            Some(Selection::StagedFile(idx)) => (true, idx),
            _ => return vec![], // Headers, directories, or nothing selected
        };

        let (file_path, status_str) = if is_staged {
            if let Some(file) = self.staged_files.get(idx) {
                let path = PathBuf::from(&file.path);
                let status = match file.status {
                    'A' => t.git_status_added(),
                    'M' => t.git_status_modified(),
                    'D' => t.git_status_deleted(),
                    'R' => t.git_status_renamed(),
                    c => c.to_string(),
                };
                (path, status)
            } else {
                return vec![];
            }
        } else if let Some(file) = self.unstaged_files.get(idx) {
            let path = PathBuf::from(&file.path);
            let status = if file.untracked {
                t.git_status_untracked()
            } else {
                match file.status {
                    'M' => t.git_status_modified(),
                    'D' => t.git_status_deleted(),
                    c => c.to_string(),
                }
            };
            (path, status)
        } else {
            return vec![];
        };

        let Some(repo_path) = self.work_dir() else {
            return vec![];
        };

        // Get full path for file stats
        let full_path = repo_path.join(&file_path);

        // Get file metadata (size + line count combined)
        let size_info = if full_path.exists() {
            let size = std::fs::metadata(&full_path).map(|m| m.len()).unwrap_or(0);
            let lines = std::fs::read_to_string(&full_path)
                .map(|s| s.lines().count())
                .unwrap_or(0);
            format!("{} ({} LOC)", format_bytes(size), lines)
        } else {
            t.git_props_deleted().to_string()
        };

        // Get diff stats
        let diff_stats = git::get_file_diff_stats(&repo_path, &file_path, is_staged);
        let diff_info = format!("+{} -{}", diff_stats.additions, diff_stats.deletions);

        // Build data for modal
        let data = vec![
            (
                t.git_props_path().to_string(),
                file_path.display().to_string(),
            ),
            (t.git_props_size().to_string(), size_info),
            (t.git_props_status().to_string(), status_str),
            (t.git_props_diff().to_string(), diff_info),
        ];

        // Build action buttons (Edit only for existing files, Diff for all, Revert for all)
        let mut buttons = Vec::new();
        if full_path.exists() {
            buttons.push(ActionButton::new(t.git_action_edit(), "edit"));
        }
        buttons.push(ActionButton::new(t.git_action_diff(), "diff"));
        buttons.push(ActionButton::new(t.git_action_revert(), "revert"));
        buttons.push(ActionButton::new(t.git_action_close(), "close"));

        // Select Close button by default
        let selected_button = buttons.len().saturating_sub(1);

        let modal_title = t.git_file_properties_title().to_string();
        let modal =
            InfoActionModal::new(modal_title, data, buttons).with_selected_button(selected_button);

        // Store modal request
        self.modal_request = Some((
            PendingAction::GitFileAction {
                file_path,
                repo_path,
                is_staged,
            },
            ActiveModal::InfoAction(Box::new(modal)),
        ));

        vec![]
    }

    /// Show another branch: the working copy it is checked out in, or — for
    /// one checked out nowhere — how far it is from HEAD. Nothing is checked
    /// out.
    pub(crate) fn view_branch(&mut self, branch_idx: usize) -> Vec<PanelEvent> {
        let Some(name) = self.branches.get(branch_idx).cloned() else {
            return vec![];
        };
        let viewed = (self.branch.as_deref() != Some(name.as_str())).then_some(name);
        if viewed == self.viewed {
            return vec![];
        }
        self.viewed = viewed;
        self.show_new_view()
    }

    /// Select another repository, back on its main copy.
    pub(crate) fn select_repo(&mut self, repo_idx: usize) -> Vec<PanelEvent> {
        if repo_idx == self.repo_manager.selected_index() {
            return vec![];
        }
        self.repo_manager.select(repo_idx);
        self.viewed = None;
        self.worktrees.clear();
        self.show_new_view()
    }

    /// Drop the previous working copy's files and load the new view. The
    /// app re-registers watchers so a worktree outside the repository is
    /// watched too.
    fn show_new_view(&mut self) -> Vec<PanelEvent> {
        self.unstaged_files.clear();
        self.staged_files.clear();
        self.rebuild_trees();
        self.cursor = 0;
        self.scroll_offset = 0;
        self.selected_button = 0;
        self.watched_root = None;
        self.refresh();
        vec![PanelEvent::WorkingDirectoryChanged]
    }

    /// Check the viewed branch out into the repository's main copy, on a
    /// worker: a switch between distant branches rewrites the tree and runs
    /// hooks and filters.
    fn checkout_viewed(&mut self) {
        if self.git_op.is_some() {
            return;
        }
        let (Some(repo), Some(name)) = (
            self.repo_manager.current().map(Path::to_path_buf),
            self.viewed.clone(),
        ) else {
            return;
        };
        let branch = name.clone();
        self.start_git_op(
            termide_i18n::t().busy_switching_branch(),
            move || git::checkout_branch(&repo, &branch),
            GitOpDone::Checkout { name },
        );
    }

    /// Get list of buttons that should be visible based on current state
    pub(crate) fn get_visible_buttons(&self) -> Vec<Button> {
        let mut buttons = Vec::new();

        // If no repos found, show Init button only
        if self.repo_manager.is_empty() {
            if !self.initial_paths.is_empty() {
                buttons.push(Button::Init);
            }
            return buttons;
        }

        // A branch checked out nowhere offers to check it out, and its history
        if self.viewing_unchecked_branch() {
            buttons.push(Button::Checkout);
            buttons.push(Button::Log);
            return buttons;
        }

        // Show spinner button if push/pull in progress; fetch doesn't block Push/Pull
        if self.git_operation_in_progress {
            match self.current_operation.as_deref() {
                Some("push") => {
                    buttons.push(Button::Pushing);
                    return buttons;
                }
                Some("pull") => {
                    buttons.push(Button::Pulling);
                    return buttons;
                }
                _ => {} // fetch or other: fall through to show Push/Pull
            }
        }

        // Stage all — if there are unstaged files
        if !self.unstaged_files.is_empty() {
            buttons.push(Button::StageAll);
        }

        // Unstage all — if there are staged files
        if !self.staged_files.is_empty() {
            buttons.push(Button::UnstageAll);
        }

        // Revert all — if there are any local changes
        if !self.unstaged_files.is_empty() || !self.staged_files.is_empty() {
            buttons.push(Button::RevertAll);
        }

        // Log — always show when repo exists
        buttons.push(Button::Log);

        // Diff - show if there are any changes (unstaged or staged)
        if !self.unstaged_files.is_empty() || !self.staged_files.is_empty() {
            buttons.push(Button::Diff);
        }

        // Pull - only if behind > 0
        if self.behind > 0 {
            buttons.push(Button::Pull);
        }

        // Push - only if ahead > 0
        if self.ahead > 0 {
            buttons.push(Button::Push);
        }

        // Commit - only if there are staged files
        if !self.staged_files.is_empty() {
            buttons.push(Button::Commit);
        }

        // Stash — visible only if there are stashes or local changes
        let has_local_changes = !self.unstaged_files.is_empty() || !self.staged_files.is_empty();
        if self.stash_count > 0 || has_local_changes {
            buttons.push(Button::Stash(self.stash_count));
        }

        buttons
    }

    /// Keep the selection on `held`, the button selected before the row
    /// changed, wherever it now stands while the buttons have the focus;
    /// otherwise, or when it is gone, on the nearest place still in the row,
    /// so the selection never points past its end.
    pub(crate) fn keep_button(&mut self, held: Option<Button>) {
        let buttons = self.get_visible_buttons();
        let focused = self.current_section == Section::Buttons;
        let same = held.filter(|_| focused).and_then(|held| {
            buttons
                .iter()
                .position(|b| std::mem::discriminant(b) == std::mem::discriminant(&held))
        });
        self.selected_button =
            same.unwrap_or_else(|| self.selected_button.min(buttons.len().saturating_sub(1)));
    }

    /// Execute button action
    pub(crate) fn execute_button(&mut self) -> Vec<PanelEvent> {
        let buttons = self.get_visible_buttons();
        if self.selected_button >= buttons.len() {
            return vec![];
        }
        let button = buttons[self.selected_button];
        match button {
            Button::StageAll => {
                self.do_stage_all();
                vec![]
            }
            Button::UnstageAll => {
                self.do_unstage_all();
                vec![]
            }
            Button::RevertAll => self.initiate_revert_all(),
            Button::Checkout => {
                self.checkout_viewed();
                vec![]
            }
            Button::Log => {
                if let Some(repo) = self.repo_manager.current() {
                    vec![PanelEvent::OpenGitLog {
                        repo_path: repo.to_path_buf(),
                        branch: self.viewed.clone(),
                    }]
                } else {
                    vec![]
                }
            }
            Button::Diff => {
                if let Some(repo) = self.work_dir() {
                    vec![PanelEvent::OpenGitDiff {
                        repo_path: repo.to_path_buf(),
                        commit_hash: None,
                        file_path: None,
                    }]
                } else {
                    vec![]
                }
            }
            Button::Commit => {
                if let Some(repo) = self.work_dir() {
                    let staged_count = self.staged_files.len();
                    let repo_name = self
                        .repo_manager
                        .current()
                        .map(git::get_repo_name)
                        .unwrap_or_default();
                    let branch_name = self
                        .shown_branch()
                        .map(str::to_string)
                        .unwrap_or_else(|| termide_i18n::t().git_branch_detached().to_string());
                    let modal =
                        termide_modal::CommitModal::new(staged_count, repo_name, branch_name);
                    self.modal_request = Some((
                        termide_state::PendingAction::GitCommit {
                            repo_path: repo.to_path_buf(),
                        },
                        termide_modal::ActiveModal::Commit(Box::new(modal)),
                    ));
                }
                vec![]
            }
            Button::Pull => {
                if let Some(repo) = self.work_dir() {
                    vec![PanelEvent::GitOperation {
                        operation: GitOperationType::Pull,
                        repo_path: repo.to_path_buf(),
                    }]
                } else {
                    vec![]
                }
            }
            Button::Push => {
                if let Some(repo) = self.work_dir() {
                    vec![PanelEvent::GitOperation {
                        operation: GitOperationType::Push,
                        repo_path: repo.to_path_buf(),
                    }]
                } else {
                    vec![]
                }
            }
            Button::Pushing | Button::Pulling => {
                // Click on spinner button cancels the operation
                vec![PanelEvent::CancelGitOperation]
            }
            Button::Stash(_) => {
                if let (Some(repo), Some(area)) = (self.work_dir(), self.stash_button_area) {
                    let has_changes =
                        !self.unstaged_files.is_empty() || !self.staged_files.is_empty();
                    vec![PanelEvent::OpenStashDropdown {
                        repo_path: repo.to_path_buf(),
                        button_area: area,
                        has_changes,
                    }]
                } else {
                    vec![]
                }
            }
            Button::Init => {
                // Initialize a new git repository in the first initial path
                if let Some(path) = self.initial_paths.first().cloned() {
                    match git::init_repo(&path) {
                        Ok(()) => {
                            // Refresh to detect the new repo, through the manager
                            // that already holds the project's scope.
                            self.repo_manager.update(&self.initial_paths);
                            self.refresh();
                            let t = termide_i18n::t();
                            self.status_message =
                                Some((t.git_init_success(&path.display().to_string()), false));
                        }
                        Err(e) => {
                            let t = termide_i18n::t();
                            self.status_message = Some((t.git_init_failed_fmt(&e), true));
                        }
                    }
                }
                vec![]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;
    use std::time::{Duration, Instant};

    use termide_core::{Panel, PanelEvent};

    use crate::types::Button;
    use crate::GitStatusPanel;

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }

    /// A repository on `main` with `side` one commit ahead and checked out
    /// nowhere, and `wt` checked out in a linked worktree next to it that
    /// holds an untracked file.
    fn repo() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let root_path = dunce::canonicalize(root.path()).unwrap();
        let repo = root_path.join("repo");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "one"]);
        git(&repo, &["checkout", "-q", "-b", "side"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "two"]);
        git(&repo, &["checkout", "-q", "main"]);
        let worktree = root_path.join("wt");
        git(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "wt",
                worktree.to_str().unwrap(),
            ],
        );
        std::fs::write(worktree.join("new.txt"), "x").unwrap();
        (root, repo, worktree)
    }

    fn settle(panel: &mut GitStatusPanel) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while panel.git_op.is_some() || panel.refresh_rx.is_some() || panel.refresh_pending {
            assert!(Instant::now() < deadline, "refresh never landed");
            panel.poll_git_op();
            panel.poll_refresh();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn index_of(panel: &GitStatusPanel, name: &str) -> usize {
        panel.branches.iter().position(|b| b == name).unwrap()
    }

    fn status_events(panel: &mut GitStatusPanel) -> Vec<(String, bool)> {
        panel
            .tick()
            .into_iter()
            .filter_map(|e| match e {
                PanelEvent::SetStatusMessage { message, is_error } => Some((message, is_error)),
                _ => None,
            })
            .collect()
    }

    /// Choosing a branch checked out nowhere only shows it; the Checkout
    /// button is what moves the main copy onto it.
    #[test]
    fn a_branch_checked_out_nowhere_is_shown_until_checked_out() {
        let (_root, repo, _worktree) = repo();
        let mut panel = GitStatusPanel::new_for_repo(repo.clone(), None);
        settle(&mut panel);
        assert_eq!(panel.branch.as_deref(), Some("main"));

        panel.view_branch(index_of(&panel, "side"));
        settle(&mut panel);
        assert_eq!(
            termide_git::get_current_branch(&repo).as_deref(),
            Some("main")
        );
        assert!(panel.viewing_unchecked_branch());
        assert_eq!((panel.ahead, panel.behind), (1, 0));
        assert_eq!(
            panel.get_visible_buttons(),
            vec![Button::Checkout, Button::Log]
        );

        panel.selected_button = 0;
        panel.execute_button();
        // The switch runs on a worker, named for the busy indicator.
        let t = termide_i18n::t();
        assert_eq!(
            panel.busy().map(|(label, _)| label),
            Some(t.busy_switching_branch())
        );
        settle(&mut panel);
        assert!(panel.busy().is_none());
        assert_eq!(
            termide_git::get_current_branch(&repo).as_deref(),
            Some("side")
        );
        assert_eq!(panel.viewed, None);
        assert_eq!(panel.shown_branch(), Some("side"));
        let messages = status_events(&mut panel);
        assert!(matches!(&messages[..], [(_, false)]), "{messages:?}");
    }

    /// A branch checked out in a linked worktree shows that working copy,
    /// and the panel acts in it.
    #[test]
    fn a_worktree_branch_shows_its_working_copy() {
        let (_root, repo, worktree) = repo();
        let mut panel = GitStatusPanel::new_for_repo(repo.clone(), None);
        settle(&mut panel);
        assert!(panel.unstaged_files.is_empty());
        assert!(panel.branch_label(index_of(&panel, "wt")).ends_with(" ⧉"));
        assert!(panel
            .branch_label(index_of(&panel, "main"))
            .starts_with('●'));

        let events = panel.view_branch(index_of(&panel, "wt"));
        assert!(matches!(&events[..], [PanelEvent::WorkingDirectoryChanged]));
        settle(&mut panel);
        let work_dir = panel.work_dir().map(|d| dunce::canonicalize(d).unwrap());
        assert_eq!(work_dir, Some(worktree.clone()));
        let files: Vec<_> = panel.unstaged_files.iter().map(|f| &f.path).collect();
        assert_eq!(files, vec![Path::new("new.txt")]);

        // Back on the main copy's branch the worktree's files are gone.
        panel.view_branch(index_of(&panel, "main"));
        settle(&mut panel);
        assert_eq!(panel.viewed, None);
        assert!(panel.unstaged_files.is_empty());
    }

    /// git refuses to check out a branch another worktree holds; its words
    /// reach the user as an error instead of vanishing.
    #[test]
    fn a_refused_checkout_reports_the_error() {
        let (_root, repo, _worktree) = repo();
        let mut panel = GitStatusPanel::new_for_repo(repo.clone(), None);
        settle(&mut panel);
        // Force the view onto the worktree's branch as if it were checked
        // out nowhere, the way a stale worktree list would.
        panel.viewed = Some("wt".to_string());
        panel.worktrees.clear();
        panel.checkout_viewed();
        settle(&mut panel);
        let messages = status_events(&mut panel);
        assert!(
            matches!(&messages[..], [(text, true)] if text.contains("wt")),
            "{messages:?}"
        );
        assert_eq!(
            termide_git::get_current_branch(&repo).as_deref(),
            Some("main")
        );
    }

    /// `MarkStale` comes to every panel of a project being left, and to a
    /// panel collapsed to its title on each watcher batch: it runs no git on
    /// the UI thread. The title's counts catch up from a background refresh
    /// that shows no loading spinner.
    #[test]
    fn mark_stale_refreshes_the_title_in_the_background() {
        let (_root, repo, _worktree) = repo();
        let mut panel = GitStatusPanel::new_for_repo(repo.clone(), None);
        settle(&mut panel);
        assert!(panel.unstaged_files.is_empty());
        std::fs::write(repo.join("new.txt"), "x").unwrap();

        panel.handle_command(termide_core::PanelCommand::MarkStale);
        assert!(panel.unstaged_files.is_empty(), "git ran on the UI thread");
        assert!(!panel.is_loading, "the title shows a spinner");

        settle(&mut panel);
        assert!(panel.title().contains("*1 "), "{}", panel.title());
    }

    /// The background pass `MarkStale` starts brings what the panel missed,
    /// so the return to it (`RefreshIfStale`) runs git no second time.
    #[test]
    fn a_landed_stale_refresh_is_not_repeated_on_return() {
        use termide_core::PanelCommand;
        let (_root, repo, _worktree) = repo();
        let mut panel = GitStatusPanel::new_for_repo(repo.clone(), None);
        settle(&mut panel);
        std::fs::write(repo.join("new.txt"), "x").unwrap();

        panel.handle_command(PanelCommand::MarkStale);
        assert!(panel.is_stale);
        settle(&mut panel);
        assert!(!panel.is_stale, "the landed pass left the panel stale");
        assert_eq!(panel.unstaged_files.len(), 1);

        let result = panel.handle_command(PanelCommand::RefreshIfStale);
        assert!(!result.needs_redraw());
        assert!(panel.refresh_rx.is_none(), "refreshed again on return");
        assert!(!panel.is_loading);
    }

    /// A `MarkStale` arriving while a refresh runs queues a pass as quiet as
    /// its own, whatever the running one shows, and the panel stays stale
    /// until that pass, the one started after it, lands. Returning meanwhile
    /// waits for it rather than starting another, with the spinner shown.
    #[test]
    fn a_stale_mark_during_a_refresh_queues_a_quiet_pass() {
        use termide_core::PanelCommand;
        let (_root, repo, _worktree) = repo();
        let mut panel = GitStatusPanel::new_for_repo(repo.clone(), None);
        settle(&mut panel);

        panel.refresh();
        panel.handle_command(PanelCommand::MarkStale);
        assert!(panel.refresh_pending);
        assert!(!panel.refresh_pending_loud);
        while panel.refresh_pending {
            panel.poll_refresh();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(panel.refresh_rx.is_some(), "the queued pass runs");
        assert!(!panel.is_loading, "the queued pass shows a spinner");
        assert!(panel.is_stale, "cleared by a pass that predates the mark");

        let result = panel.handle_command(PanelCommand::RefreshIfStale);
        assert!(result.needs_redraw());
        assert!(panel.is_loading);
        assert!(!panel.refresh_pending, "a second pass queued on return");
        settle(&mut panel);
        assert!(!panel.is_loading);
        assert!(!panel.is_stale);
    }

    /// When the button row changes under a refresh, the selection stays on
    /// its button, or on one still in the row when that one is gone.
    #[test]
    fn the_selected_button_follows_a_changed_row() {
        let (_root, repo, _worktree) = repo();
        std::fs::write(repo.join("new.txt"), "x").unwrap();
        let mut panel = GitStatusPanel::new_for_repo(repo.clone(), None);
        settle(&mut panel);
        panel.current_section = crate::Section::Buttons;
        let buttons = panel.get_visible_buttons();
        panel.selected_button = buttons.iter().position(|b| *b == Button::Log).unwrap();
        let last = buttons.len() - 1;

        std::fs::remove_file(repo.join("new.txt")).unwrap();
        panel.refresh();
        settle(&mut panel);
        assert_eq!(
            panel.get_visible_buttons()[panel.selected_button],
            Button::Log
        );

        std::fs::write(repo.join("new.txt"), "x").unwrap();
        panel.refresh();
        settle(&mut panel);
        panel.selected_button = last;
        std::fs::remove_file(repo.join("new.txt")).unwrap();
        panel.refresh();
        settle(&mut panel);
        assert!(panel.selected_button < panel.get_visible_buttons().len());
    }
}
