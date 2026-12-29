//! Panel management: close, focus, and path collection.

// Note: PanelExt is used for panel-specific path queries that require concrete type access.

use std::path::PathBuf;

use super::App;
use crate::PanelExt;

impl App {
    /// Close active panel and switch focus to next visible panel
    pub(super) fn close_panel_at_index(&mut self) {
        // A save made on the way out (the close prompt's Save) is announced
        // now, not on the next tick, which no longer finds the editor: the
        // plugins hear of it and the server gets `didSave` before `didClose`.
        if self
            .layout_manager
            .active_panel_mut()
            .is_some_and(|panel| panel.as_editor_mut().is_some())
        {
            self.announce_saves();
        }

        // Before closing, cleanup temporary files if this is an unsaved editor
        if let Some(panel) = self.layout_manager.active_panel_mut() {
            if let Some(editor) = panel.as_editor_mut() {
                // Cleanup LSP before closing
                if let Some(ref lsp_manager) = self.state.lsp_manager {
                    editor.cleanup_lsp(lsp_manager);
                }

                // Check if editor has a temporary unsaved buffer file
                if let Some(filename) = editor.unsaved_buffer_file() {
                    // Get the project directory and delete the temporary file
                    if let Ok(project_dir) =
                        termide_project::ProjectLayout::get_project_dir(&self.project_root)
                    {
                        if let Err(e) =
                            termide_project::delete_unsaved_buffer(&project_dir, filename)
                        {
                            log::warn!("Failed to delete unsaved buffer file: {}", e);
                        }
                    }
                }
            }
        }

        // Check if editor was editing bookmarks.toml - reload bookmarks on close
        if let Some(panel) = self.layout_manager.active_panel_mut() {
            if let Some(editor) = panel.as_editor() {
                if let Some(path) = editor.file_path() {
                    if let Ok(bookmarks_path) = termide_config::BookmarksConfig::config_file_path()
                    {
                        if path == bookmarks_path {
                            self.state.bookmarks = termide_config::BookmarksConfig::load();
                        }
                    }
                }
            }
        }

        // An agent panel's delegated tasks are its own: they stop with it.
        // One following another agent's task gives the cards it holds back
        // to the panel that delegated it.
        let mut cards = None;
        if let Some(agent) = self
            .layout_manager
            .active_panel_mut()
            .and_then(|panel| panel.downcast_mut::<termide_panel_agent::AgentPanel>())
        {
            termide_panel_agent::live::stop_all(agent.panel_id());
            // Nothing parked at a limit waits for a panel that is gone; its
            // own log stays where it stopped, and a reopen offers it again.
            termide_panel_agent::live::clear_parked_of(agent.panel_id());
            if let Some(parent) = agent.delegated_by() {
                cards = Some((parent, agent.release_cards()));
            }
        }

        // Calculate available width for panel groups
        let terminal_width = self.state.terminal.width;

        // Close active panel (LayoutManager handles active panel tracking);
        // an agent's terminal goes back to the agent, a background command's
        // to the command, still running.
        if !self.collapse_agent_terminal() && !self.collapse_background_command() {
            let _ = self.layout_manager.close_active_panel(terminal_width);
        }
        // Release the watch the closed panel held.
        self.state.needs_watcher_registration = true;
        if let Some((parent, cards)) = cards {
            self.give_cards(parent, cards);
        }
        self.auto_save_layout();

        // Re-sync outline panel after editor close
        self.resync_outline();

        // Note: FileManager reload removed - FS watcher handles git status updates
        // when files change. Cascade reload caused O(n*m) delays on panel close.

        // A file manager at the project root when no panels remain
        if self.layout_manager.panel_groups.is_empty() {
            // In $EDITOR mode (launched with file arguments), closing the last
            // panel returns control to the launching tool (git, crontab, ...)
            // like nano/vim would, instead of leaving an empty shell behind.
            if !self.persist_layout {
                // Through the quit request, which asks first when a project
                // left open in the background still runs something.
                if let Err(e) = self.handle_quit_request() {
                    log::error!("Failed to quit: {}", e);
                }
                return;
            }
            let file_manager =
                termide_panel_file_manager::FileManager::new_with_path(self.project_root.clone());
            self.add_panel(Box::new(file_manager));
        }

        // Active panel tracking is handled by LayoutManager
        // No need to manually update active_panel index
    }

    /// Close a specific editor panel identified by its file path.
    ///
    /// Searches all panel groups for an editor whose file_path matches,
    /// temporarily focuses that panel, and closes it. This is used for
    /// the "save and close" flow where the upload completes asynchronously
    /// and the user may have switched to a different panel in the meantime.
    pub(super) fn close_editor_by_path(&mut self, path: &std::path::Path) {
        // Find the group and panel index of the editor with this path
        let mut target = None;
        for (group_idx, group) in self.layout_manager.panel_groups.iter().enumerate() {
            for (panel_idx, panel) in group.panels().iter().enumerate() {
                if let Some(editor) = panel.as_editor() {
                    if editor.file_path() == Some(path) {
                        target = Some((group_idx, panel_idx));
                        break;
                    }
                }
            }
            if target.is_some() {
                break;
            }
        }

        let Some((group_idx, panel_idx)) = target else {
            log::warn!(
                "close_editor_by_path: editor not found for {}",
                path.display()
            );
            return;
        };

        // Save and restore current focus so we don't disrupt the user
        let saved_focus = self.layout_manager.focus;
        self.layout_manager.focus = group_idx;

        // Expand the target panel within its group so close_panel_at_index targets it
        self.layout_manager.panel_groups[group_idx].set_expanded(panel_idx);

        self.close_panel_at_index();

        // Restore focus (adjust if the closed group was removed)
        if !self.layout_manager.panel_groups.is_empty() {
            self.layout_manager.focus = saved_focus.min(self.layout_manager.panel_groups.len() - 1);
        }
    }

    /// Clear uploading flag on the editor with the given file path.
    pub(super) fn clear_editor_uploading_flag(&mut self, path: &std::path::Path) {
        for panel in self.layout_manager.iter_all_panels_mut() {
            if let Some(editor) = panel.as_editor_mut() {
                if editor.file_path() == Some(path) {
                    editor.set_uploading(false);
                    return;
                }
            }
        }
    }

    /// The upload of the editor with this path failed or was cancelled:
    /// its buffer is unsaved again.
    pub(super) fn editor_upload_failed(&mut self, path: &std::path::Path) {
        for panel in self.layout_manager.iter_all_panels_mut() {
            if let Some(editor) = panel.as_editor_mut() {
                if editor.file_path() == Some(path) {
                    editor.upload_failed();
                    return;
                }
            }
        }
    }

    /// Collect all working directory paths from all panels
    /// Returns deduplicated list of paths from all panel types (FM, Terminal, Editor, etc.)
    pub(super) fn collect_panel_paths(&self) -> Vec<PathBuf> {
        use std::collections::HashSet;

        let mut unique_paths: HashSet<PathBuf> = HashSet::new();

        // Collect all unique paths from all panels in groups
        for group in &self.layout_manager.panel_groups {
            for panel in group.panels() {
                // Get working directory from any panel type
                if let Some(dir) = panel.get_working_directory() {
                    unique_paths.insert(dir);
                }
            }
        }

        unique_paths.into_iter().collect()
    }

    /// Paths the git panels search for repositories: every panel working
    /// directory plus the project root.
    ///
    /// The project root is included because panel directories alone lose it as
    /// soon as every panel navigates elsewhere — the repository termide was
    /// started in would then vanish from the repo dropdown.
    pub(super) fn collect_repo_search_paths(&self) -> Vec<PathBuf> {
        let mut paths = self.collect_panel_paths();
        if !paths.contains(&self.project_root) {
            paths.push(self.project_root.clone());
        }
        paths
    }

    /// Find all panels that have working directories
    /// Returns deduplicated and sorted list of paths from all panel types (FM, Terminal, Editor)
    /// For remote file managers, returns full URLs (e.g., sftp://user@host/path)
    pub(super) fn find_all_other_panel_paths(&self) -> Vec<String> {
        use std::collections::HashSet;

        let mut unique_paths: HashSet<String> = HashSet::new();

        // Collect all unique paths from all panels in groups
        // Use get_working_directory_display() to get full URLs for remote paths
        for group in &self.layout_manager.panel_groups {
            for panel in group.panels() {
                if let Some(path_str) = panel.get_working_directory_display() {
                    unique_paths.insert(path_str);
                }
            }
        }

        // Directories end in a slash; sorted for a steady order.
        let mut paths: Vec<String> = unique_paths
            .into_iter()
            .map(|path| {
                if path.ends_with('/') {
                    path
                } else {
                    format!("{path}/")
                }
            })
            .collect();
        paths.sort();
        paths
    }

    /// Working directories of the file managers other than the focused panel,
    /// nearest group first: the focused group itself, then the neighbouring
    /// columns outward, the right one before the left one at equal distance.
    /// Remote file managers report full URLs, as in
    /// [`find_all_other_panel_paths`](Self::find_all_other_panel_paths).
    pub(super) fn other_file_manager_paths(&self) -> Vec<String> {
        let focus = self.layout_manager.focus;
        let mut found: Vec<((usize, bool), String)> = Vec::new();
        for (gi, group) in self.layout_manager.panel_groups.iter().enumerate() {
            for (pi, panel) in group.panels().iter().enumerate() {
                if gi == focus && pi == group.expanded_index() {
                    continue;
                }
                if !panel.is::<termide_panel_file_manager::FileManager>() {
                    continue;
                }
                if let Some(path) = panel.get_working_directory_display() {
                    found.push(((gi.abs_diff(focus), gi < focus), path));
                }
            }
        }
        found.sort_by_key(|(distance, _)| *distance);
        found.into_iter().map(|(_, path)| path).collect()
    }

    /// Refresh all FM panels that show specified directory
    pub(super) fn refresh_fm_panels(&mut self, directory: &std::path::Path) {
        // Refresh all FileManager panels showing this directory
        for group in &mut self.layout_manager.panel_groups {
            for panel in group.panels_mut() {
                if let Some(fm) = panel.as_file_manager_mut() {
                    // Check if FM working directory matches target
                    let fm_dir = fm.get_current_directory();
                    if fm_dir == directory {
                        // Refresh directory contents (preserving selection)
                        let _ = fm.reload_directory();
                    }
                }
            }
        }
    }
}
