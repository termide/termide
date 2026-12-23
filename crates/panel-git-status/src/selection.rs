//! Selection, section navigation, cursor movement, and click hit-testing.

use std::path::PathBuf;

use unicode_width::UnicodeWidthStr;

use termide_core::PanelEvent;

use crate::tree;
use crate::types::{Section, Selection};
use crate::GitStatusPanel;

impl GitStatusPanel {
    /// Move to next section
    pub(crate) fn next_section(&mut self) {
        self.current_section = match self.current_section {
            Section::RepoSelector => Section::BranchSelector,
            Section::BranchSelector => {
                let total_files = self.unstaged_files.len() + self.staged_files.len();
                if total_files > 0 {
                    Section::Files
                } else {
                    Section::Buttons
                }
            }
            Section::Files => Section::Buttons,
            Section::Buttons => Section::RepoSelector,
        };
    }

    /// Move to previous section
    pub(crate) fn prev_section(&mut self) {
        self.current_section = match self.current_section {
            Section::RepoSelector => Section::Buttons,
            Section::BranchSelector => Section::RepoSelector,
            Section::Files => Section::BranchSelector,
            Section::Buttons => {
                let total_files = self.unstaged_files.len() + self.staged_files.len();
                if total_files > 0 {
                    Section::Files
                } else {
                    Section::BranchSelector
                }
            }
        };
    }

    /// Number of items in unstaged section (visible tree nodes)
    pub(crate) fn unstaged_item_count(&self) -> usize {
        self.unstaged.visible.len()
    }

    /// Number of items in staged section (visible tree nodes)
    pub(crate) fn staged_item_count(&self) -> usize {
        self.staged.visible.len()
    }

    /// Get current selection based on cursor position (virtual line)
    pub(crate) fn get_selection(&self) -> Option<Selection> {
        let unstaged_header = 0;
        let unstaged_start = 1;
        let unstaged_end = unstaged_start + self.unstaged_item_count();
        let staged_header = unstaged_end;
        let staged_start = staged_header + 1;

        if self.cursor == unstaged_header && !self.unstaged_files.is_empty() {
            Some(Selection::UnstagedHeader)
        } else if self.cursor >= unstaged_start && self.cursor < unstaged_end {
            let idx = self.cursor - unstaged_start;
            if let Some(&tree_idx) = self.unstaged.visible.get(idx) {
                match self.unstaged.tree[tree_idx].kind {
                    tree::TreeNodeKind::Directory { .. } => Some(Selection::UnstagedDir(tree_idx)),
                    tree::TreeNodeKind::File { file_index, .. } => {
                        Some(Selection::UnstagedFile(file_index))
                    }
                }
            } else {
                None
            }
        } else if self.cursor == staged_header && !self.staged_files.is_empty() {
            Some(Selection::StagedHeader)
        } else if self.cursor >= staged_start {
            let idx = self.cursor - staged_start;
            if let Some(&tree_idx) = self.staged.visible.get(idx) {
                match self.staged.tree[tree_idx].kind {
                    tree::TreeNodeKind::Directory { .. } => Some(Selection::StagedDir(tree_idx)),
                    tree::TreeNodeKind::File { file_index, .. } => {
                        Some(Selection::StagedFile(file_index))
                    }
                }
            } else {
                None
            }
        } else {
            None
        }
    }

    /// Check if a virtual line is selectable (files and headers with buttons)
    pub(crate) fn is_selectable_line(&self, vline: usize) -> bool {
        let unstaged_end = 1 + self.unstaged_item_count();
        let staged_end = unstaged_end + 1 + self.staged_item_count();
        self.is_selectable_line_with_bounds(vline, unstaged_end, staged_end)
    }

    /// Check if a virtual line is selectable, using pre-calculated boundaries.
    /// Use this in loops to avoid recalculating counts every iteration.
    fn is_selectable_line_with_bounds(
        &self,
        vline: usize,
        unstaged_end: usize,
        staged_end: usize,
    ) -> bool {
        let unstaged_header = 0;
        let staged_header = unstaged_end;

        if vline == unstaged_header {
            !self.unstaged_files.is_empty()
        } else if vline == staged_header {
            !self.staged_files.is_empty()
        } else {
            vline > unstaged_header && vline < staged_end && vline != staged_header
        }
    }

    /// Check if there are any files (unstaged or staged)
    fn has_any_files(&self) -> bool {
        !self.unstaged_files.is_empty() || !self.staged_files.is_empty()
    }

    /// Get first selectable virtual line
    pub(crate) fn first_selectable_line(&self) -> usize {
        if !self.unstaged_files.is_empty() {
            0 // Unstaged header
        } else if !self.staged_files.is_empty() {
            1 // Staged header (vline = 1 when no unstaged files)
        } else {
            0
        }
    }

    /// Get last selectable virtual line
    pub(crate) fn last_selectable_line(&self) -> usize {
        let unstaged_end = 1 + self.unstaged_item_count();
        let staged_end = unstaged_end + 1 + self.staged_item_count();
        let total = self.total_virtual_lines();
        for vline in (0..total).rev() {
            if self.is_selectable_line_with_bounds(vline, unstaged_end, staged_end) {
                return vline;
            }
        }
        0
    }

    /// Find the nearest selectable line to the given position
    /// Prefers moving backward (up) when current line is not selectable
    pub(crate) fn find_nearest_selectable_line(&self, vline: usize) -> usize {
        let unstaged_end = 1 + self.unstaged_item_count();
        let staged_end = unstaged_end + 1 + self.staged_item_count();
        // Try moving backward first (more natural for cursor adjustment after refresh)
        for offset in 1..=vline {
            let target = vline - offset;
            if self.is_selectable_line_with_bounds(target, unstaged_end, staged_end) {
                return target;
            }
        }
        // If nothing found backward, try forward
        let total = self.total_virtual_lines();
        for target in (vline + 1)..total {
            if self.is_selectable_line_with_bounds(target, unstaged_end, staged_end) {
                return target;
            }
        }
        // Fallback to first selectable
        self.first_selectable_line()
    }

    /// Cursor position is the virtual line directly
    fn cursor_to_virtual_line(&self) -> usize {
        self.cursor
    }

    /// Ensure cursor is visible in viewport
    pub(crate) fn ensure_cursor_visible(&mut self) {
        let cursor_line = self.cursor_to_virtual_line();
        self.scroll_offset = termide_ui::ensure_offset_visible(
            self.scroll_offset,
            cursor_line,
            self.viewport_height,
        );
    }

    /// Get total virtual lines count (headers + items)
    pub(crate) fn total_virtual_lines(&self) -> usize {
        2 + self.unstaged_item_count() + self.staged_item_count()
    }

    /// Item count of the currently open selector dropdown (repo or branch).
    pub(crate) fn open_dropdown_len(&self) -> usize {
        if self.repo_dropdown_open {
            if self.show_repo_filter {
                self.filtered_repo_indices().len()
            } else {
                self.repo_rows().len()
            }
        } else if self.branch_dropdown_open {
            if self.show_branch_filter {
                self.filtered_branch_indices().len()
            } else {
                self.branches.len()
            }
        } else {
            0
        }
    }

    /// Get selected files from the given section (staged or unstaged).
    pub(crate) fn get_selected_files(&self, staged: bool) -> Vec<PathBuf> {
        match self.get_selection() {
            Some(Selection::UnstagedFile(idx)) if !staged => self
                .unstaged_files
                .get(idx)
                .map(|f| f.path.clone())
                .into_iter()
                .collect(),
            Some(Selection::UnstagedDir(idx)) if !staged => {
                tree::collect_files_under(&self.unstaged.tree, idx)
            }
            Some(Selection::StagedFile(idx)) if staged => self
                .staged_files
                .get(idx)
                .map(|f| f.path.clone())
                .into_iter()
                .collect(),
            Some(Selection::StagedDir(idx)) if staged => {
                tree::collect_files_under(&self.staged.tree, idx)
            }
            _ => vec![],
        }
    }

    /// The repository-relative path of the selected file or directory row,
    /// as the global copy key puts it on the clipboard.
    pub(crate) fn selected_path(&self) -> Option<PathBuf> {
        match self.get_selection()? {
            Selection::UnstagedFile(idx) => self.unstaged_files.get(idx).map(|f| f.path.clone()),
            Selection::StagedFile(idx) => self.staged_files.get(idx).map(|f| f.path.clone()),
            Selection::UnstagedDir(idx) => self.unstaged.tree.get(idx).map(|n| n.full_path.clone()),
            Selection::StagedDir(idx) => self.staged.tree.get(idx).map(|n| n.full_path.clone()),
            Selection::UnstagedHeader | Selection::StagedHeader => None,
        }
    }

    // =========================================================================
    // Keyboard Navigation Helpers
    // =========================================================================

    /// Handle Up key navigation
    pub(crate) fn handle_up_key(&mut self) {
        match self.current_section {
            Section::RepoSelector => {
                if self.repo_dropdown_open && self.dropdown_cursor > 0 {
                    self.dropdown_cursor -= 1;
                }
            }
            Section::BranchSelector => {
                if self.branch_dropdown_open && self.dropdown_cursor > 0 {
                    self.dropdown_cursor -= 1;
                }
            }
            Section::Files => {
                let first = self.first_selectable_line();
                if self.cursor == first {
                    self.current_section = Section::BranchSelector;
                } else {
                    let mut new_cursor = self.cursor;
                    while new_cursor > 0 {
                        new_cursor -= 1;
                        if self.is_selectable_line(new_cursor) {
                            self.cursor = new_cursor;
                            self.ensure_cursor_visible();
                            break;
                        }
                    }
                }
            }
            Section::Buttons => {
                if self.has_any_files() {
                    self.current_section = Section::Files;
                    self.cursor = self.last_selectable_line();
                    self.ensure_cursor_visible();
                } else {
                    self.current_section = Section::BranchSelector;
                }
            }
        }
    }

    /// Handle Down key navigation
    pub(crate) fn handle_down_key(&mut self) {
        match self.current_section {
            Section::RepoSelector => {
                if self.repo_dropdown_open {
                    let len = self.open_dropdown_len();
                    if self.dropdown_cursor + 1 < len {
                        self.dropdown_cursor += 1;
                    }
                } else if self.has_any_files() {
                    self.current_section = Section::Files;
                    self.cursor = self.first_selectable_line();
                    self.ensure_cursor_visible();
                } else {
                    self.current_section = Section::Buttons;
                }
            }
            Section::BranchSelector => {
                if self.branch_dropdown_open {
                    let len = if self.show_branch_filter {
                        self.filtered_branch_indices().len()
                    } else {
                        self.branches.len()
                    };
                    if self.dropdown_cursor + 1 < len {
                        self.dropdown_cursor += 1;
                    }
                } else if self.has_any_files() {
                    self.current_section = Section::Files;
                    self.cursor = self.first_selectable_line();
                    self.ensure_cursor_visible();
                } else {
                    self.current_section = Section::Buttons;
                }
            }
            Section::Files => {
                let last = self.last_selectable_line();
                if self.cursor == last {
                    self.current_section = Section::Buttons;
                    let total = self.total_virtual_lines();
                    if total > self.viewport_height {
                        self.scroll_offset = total - self.viewport_height;
                    }
                } else {
                    let max = self.total_virtual_lines();
                    let mut new_cursor = self.cursor;
                    while new_cursor + 1 < max {
                        new_cursor += 1;
                        if self.is_selectable_line(new_cursor) {
                            self.cursor = new_cursor;
                            self.ensure_cursor_visible();
                            break;
                        }
                    }
                }
            }
            Section::Buttons => {
                // At bottom, do nothing
            }
        }
    }

    /// Handle Enter key
    pub(crate) fn handle_enter_key(&mut self) -> Vec<PanelEvent> {
        match self.current_section {
            Section::Files => {
                match self.get_selection() {
                    // A file opens in the editor, as it does in the file
                    // manager; staging has its own keys and buttons.
                    Some(Selection::UnstagedFile(_)) | Some(Selection::StagedFile(_)) => {
                        return self.open_file(false);
                    }
                    Some(Selection::UnstagedDir(idx)) => self.toggle_dir_expand(true, idx),
                    Some(Selection::StagedDir(idx)) => self.toggle_dir_expand(false, idx),
                    _ => {}
                }
                vec![]
            }
            Section::RepoSelector => {
                if self.repo_dropdown_open {
                    // When filtering, resolve the highlighted position to a real
                    // repo index; if the filter matches nothing, close without
                    // switching instead of falling back to index 0.
                    let idx = if self.show_repo_filter {
                        self.filtered_repo_indices()
                            .get(self.dropdown_cursor)
                            .copied()
                    } else {
                        // A folder opens or closes, as in the file tree; the
                        // dropdown stays.
                        if self.set_repo_dir_open(self.dropdown_cursor, None) {
                            return vec![];
                        }
                        self.repo_rows()
                            .get(self.dropdown_cursor)
                            .and_then(|row| row.repo)
                    };
                    let events = idx.map(|idx| self.select_repo(idx)).unwrap_or_default();
                    self.repo_dropdown_open = false;
                    self.reset_repo_filter();
                    return events;
                } else {
                    self.branch_dropdown_open = false;
                    self.reset_branch_filter();
                    self.open_repo_dropdown();
                }
                vec![]
            }
            Section::BranchSelector => {
                if self.branch_dropdown_open {
                    // When filtering, resolve the highlighted position to a real
                    // branch index; if the filter matches nothing, close without
                    // changing the view instead of falling back to index 0.
                    let idx = if self.show_branch_filter {
                        self.filtered_branch_indices()
                            .get(self.dropdown_cursor)
                            .copied()
                    } else {
                        Some(self.dropdown_cursor)
                    };
                    let events = idx.map(|idx| self.view_branch(idx)).unwrap_or_default();
                    self.branch_dropdown_open = false;
                    self.reset_branch_filter();
                    return events;
                } else {
                    self.branch_dropdown_open = true;
                    self.repo_dropdown_open = false;
                    self.reset_repo_filter();
                    self.dropdown_cursor = self.shown_branch_index();
                    self.dropdown_scroll = 0;
                }
                vec![]
            }
            Section::Buttons => self.execute_button(),
        }
    }

    /// Check if click column hits the expand/collapse icon of a tree directory node.
    /// Returns `Some((is_unstaged, tree_idx))` if the click is on a directory icon.
    pub(crate) fn check_dir_icon_click(
        &self,
        vline: usize,
        relative_col: usize,
    ) -> Option<(bool, usize)> {
        let unstaged_start = 1;
        let unstaged_end = unstaged_start + self.unstaged_item_count();
        let staged_start = unstaged_end + 1;

        let (is_unstaged, visible_idx) = if vline >= unstaged_start && vline < unstaged_end {
            (true, vline - unstaged_start)
        } else if vline >= staged_start {
            (false, vline - staged_start)
        } else {
            return None;
        };

        let ft = if is_unstaged {
            &self.unstaged
        } else {
            &self.staged
        };
        let (tree_nodes, visible, prefixes) = (&ft.tree, &ft.visible, &ft.prefixes);

        let &tree_idx = visible.get(visible_idx)?;
        if !matches!(
            tree_nodes[tree_idx].kind,
            tree::TreeNodeKind::Directory { .. }
        ) {
            return None;
        }

        // Rendering layout: " {prefix}{arrow} /{name}"
        // Arrow icon is at column 1 + prefix_width
        let prefix_width = prefixes.get(visible_idx).map(|p| p.width()).unwrap_or(0);
        let icon_end = 1 + prefix_width + 1; // " " + prefix + arrow char

        if relative_col <= icon_end {
            Some((is_unstaged, tree_idx))
        } else {
            None
        }
    }

    /// Check if current click is a double-click on the same item
    pub(crate) fn check_double_click(&self, now: std::time::Instant, vline: usize) -> bool {
        self.click_tracker.is_double_click_at(now, &vline)
    }

    /// Reset double-click tracking state
    pub(crate) fn reset_click_state(&mut self) {
        self.click_tracker.reset();
    }

    /// Record click for double-click detection
    pub(crate) fn record_click(&mut self, now: std::time::Instant, vline: usize) {
        self.click_tracker.record_at(now, vline);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GitStatusPanel;
    use termide_core::PanelEvent;
    use termide_git::{StagedFile, UnstagedFile};

    /// A panel over a fresh repository with one unstaged and one staged file
    /// listed, cursor on the first file row.
    fn panel_with_files() -> (tempfile::TempDir, GitStatusPanel) {
        let dir = tempfile::tempdir().unwrap();
        termide_git::init_repo(dir.path()).unwrap();
        let mut panel = GitStatusPanel::new_for_repo(dir.path().to_path_buf(), None);
        assert!(panel.repo_manager.current().is_some(), "tempdir is a repo");
        panel.unstaged_files = vec![UnstagedFile {
            path: PathBuf::from("src/lib.rs"),
            status: 'M',
            untracked: false,
        }];
        panel.staged_files = vec![StagedFile {
            path: PathBuf::from("README.md"),
            status: 'M',
        }];
        panel.rebuild_trees();
        panel.current_section = Section::Files;
        panel.cursor = panel.find_nearest_selectable_line(0);
        (dir, panel)
    }

    #[test]
    fn the_status_line_tells_the_row_under_the_cursor_or_the_whole() {
        use termide_core::Panel;
        let (_dir, mut panel) = panel_with_files();
        let stats = |additions, deletions| termide_git::DiffStats {
            additions,
            deletions,
        };
        panel.line_stats.dir = panel.work_dir().unwrap();
        panel.line_stats.unstaged = [("src/lib.rs".into(), stats(12, 3))].into();
        panel.line_stats.staged = [("README.md".into(), stats(1, 0))].into();
        let at = |panel: &mut GitStatusPanel, wanted: Selection| -> String {
            panel.cursor = (0..panel.total_virtual_lines())
                .find(|&row| {
                    panel.cursor = row;
                    panel.get_selection() == Some(wanted)
                })
                .expect("the row is listed");
            panel
                .status_segments()
                .iter()
                .map(|segment| segment.text.as_str())
                .collect()
        };
        assert_eq!(
            at(&mut panel, Selection::UnstagedFile(0)),
            " src/lib.rs │ Modified │ +12 −3"
        );
        assert_eq!(
            at(&mut panel, Selection::UnstagedDir(0)),
            " src │ Files: 1 │ +12 −3"
        );
        assert_eq!(
            at(&mut panel, Selection::StagedFile(0)),
            " README.md │ Modified │ +1 −0"
        );
        assert_eq!(
            at(&mut panel, Selection::UnstagedHeader),
            " Unstaged: 1 │ Staged: 1 │ +13 −3"
        );
        // Counted in another working copy: not these files' lines.
        panel.line_stats.dir = "/elsewhere".into();
        assert_eq!(
            at(&mut panel, Selection::UnstagedFile(0)),
            " src/lib.rs │ Modified"
        );
    }

    fn opened_path(events: &[PanelEvent]) -> Option<&PathBuf> {
        match events {
            [PanelEvent::OpenFile(path)] => Some(path),
            _ => None,
        }
    }

    /// Enter on a file row opens the file in the editor — the same gesture
    /// as in the file manager — rather than moving it in or out of the index.
    #[test]
    fn enter_on_a_file_opens_it_instead_of_staging() {
        let (_dir, mut panel) = panel_with_files();
        let repo = panel.repo_manager.current().unwrap().to_path_buf();

        // Directories start expanded, so the file under `src` has a row.
        let file_row = (0..panel.total_virtual_lines())
            .find(|&line| {
                panel.cursor = line;
                matches!(panel.get_selection(), Some(Selection::UnstagedFile(0)))
            })
            .expect("an unstaged file row");
        panel.cursor = file_row;
        let events = panel.handle_enter_key();
        assert_eq!(
            opened_path(&events),
            Some(&repo.join("src/lib.rs")),
            "{events:?}"
        );
        assert_eq!(panel.unstaged_files.len(), 1, "nothing was staged");

        let staged_row = (0..panel.total_virtual_lines())
            .find(|&line| {
                panel.cursor = line;
                matches!(panel.get_selection(), Some(Selection::StagedFile(0)))
            })
            .expect("a staged file row");
        panel.cursor = staged_row;
        let events = panel.handle_enter_key();
        assert_eq!(
            opened_path(&events),
            Some(&repo.join("README.md")),
            "{events:?}"
        );
        assert_eq!(panel.staged_files.len(), 1, "nothing was unstaged");
    }

    /// A refresh must colour directory rows by their descendants right away,
    /// not only after the user folds one: the aggregate lives in
    /// `node_status`, which the rebuild used to leave empty.
    #[test]
    fn rebuilt_trees_carry_the_directory_aggregate() {
        let (_dir, panel) = panel_with_files();
        let ft = &panel.unstaged;
        assert_eq!(ft.node_status.len(), ft.tree.len());
        let src = ft
            .tree
            .iter()
            .position(|node| node.label == "src")
            .expect("`src` directory node");
        assert!(matches!(
            ft.tree[src].kind,
            crate::tree::TreeNodeKind::Directory { .. }
        ));
        assert_eq!(
            ft.node_status[src],
            ('M', false),
            "modified child colours the directory"
        );
    }

    /// The global copy key copies the selected row's path, as the git log
    /// copies its commit hash.
    #[test]
    fn copy_takes_the_selected_rows_path() {
        use termide_core::{CommandResult, Panel, PanelCommand};
        termide_ui::clipboard::use_fake_clipboard("");
        let (_dir, mut panel) = panel_with_files();
        let file_row = (0..panel.total_virtual_lines())
            .find(|&line| {
                panel.cursor = line;
                matches!(panel.get_selection(), Some(Selection::UnstagedFile(0)))
            })
            .expect("an unstaged file row");
        panel.cursor = file_row;
        assert!(matches!(
            panel.handle_command(PanelCommand::Copy),
            CommandResult::Handled(true)
        ));
        assert_eq!(
            termide_ui::clipboard::paste().as_deref(),
            Some("src/lib.rs")
        );

        panel.cursor = 0;
        assert!(matches!(
            panel.get_selection(),
            Some(Selection::UnstagedHeader)
        ));
        assert_eq!(panel.selected_path(), None);
    }

    fn nested_panel() -> (tempfile::TempDir, GitStatusPanel) {
        let (dir, mut panel) = panel_with_files();
        panel.unstaged_files = ["src/foo/a.rs", "src/b.rs", "top.rs"]
            .into_iter()
            .map(|path| UnstagedFile {
                path: PathBuf::from(path),
                status: 'M',
                untracked: false,
            })
            .collect();
        panel.staged_files = vec![StagedFile {
            path: PathBuf::from("doc/x.md"),
            status: 'M',
        }];
        panel.rebuild_trees();
        (dir, panel)
    }

    /// The labels of the rows shown, headers left out.
    fn shown(panel: &GitStatusPanel) -> Vec<&str> {
        [&panel.unstaged, &panel.staged]
            .into_iter()
            .flat_map(|ft| ft.visible.iter().map(|&i| ft.tree[i].label.as_str()))
            .collect()
    }

    #[test]
    fn fold_all_closes_every_folder_at_every_depth_then_opens_them() {
        let (_dir, mut panel) = nested_panel();
        assert_eq!(shown(&panel).len(), 7);

        panel.toggle_all_folds();
        assert_eq!(shown(&panel), ["src", "top.rs", "doc"]);

        // A folder opened by hand shows its subfolders still folded.
        panel.toggle_dir_expand(true, 0);
        assert_eq!(shown(&panel), ["src", "foo", "b.rs", "top.rs", "doc"]);

        // One folder is open, so the key folds again first.
        panel.toggle_all_folds();
        assert_eq!(shown(&panel), ["src", "top.rs", "doc"]);
        panel.toggle_all_folds();
        assert_eq!(shown(&panel).len(), 7);
    }

    #[test]
    fn fold_all_moves_the_cursor_to_the_folder_that_hides_its_row() {
        let (_dir, mut panel) = nested_panel();
        // Rows: 0 header, 1 src, 2 foo, 3 a.rs, 4 b.rs, 5 top.rs,
        // 6 staged header, 7 doc, 8 x.md.
        panel.cursor = 3;
        assert!(matches!(
            panel.get_selection(),
            Some(Selection::UnstagedFile(0))
        ));
        panel.toggle_all_folds();
        assert_eq!(panel.cursor, 1);
        assert!(matches!(
            panel.get_selection(),
            Some(Selection::UnstagedDir(0))
        ));

        panel.toggle_all_folds();
        panel.cursor = 6;
        panel.toggle_all_folds();
        assert!(matches!(
            panel.get_selection(),
            Some(Selection::StagedHeader)
        ));
        panel.cursor = 2; // `top.rs` once folded
        panel.toggle_all_folds();
        assert_eq!(panel.cursor, 5, "top.rs keeps its row by path");
    }

    #[test]
    fn folders_a_refresh_brings_follow_the_last_fold_all() {
        let (_dir, mut panel) = nested_panel();
        panel.toggle_all_folds();
        panel.unstaged_files.push(UnstagedFile {
            path: PathBuf::from("zzz/new.rs"),
            status: 'M',
            untracked: false,
        });
        panel.rebuild_trees();
        assert_eq!(shown(&panel), ["src", "top.rs", "zzz", "doc"]);
    }

    /// Enter on a directory row still folds and unfolds it.
    #[test]
    fn enter_on_a_directory_toggles_it() {
        let (_dir, mut panel) = panel_with_files();
        let rows_before = panel.total_virtual_lines();
        panel.cursor = (0..rows_before)
            .find(|&line| {
                panel.cursor = line;
                matches!(panel.get_selection(), Some(Selection::UnstagedDir(_)))
            })
            .expect("a directory row");
        assert!(panel.handle_enter_key().is_empty());
        assert_ne!(
            panel.total_virtual_lines(),
            rows_before,
            "directory toggled"
        );
    }
}
