//! Remote file transfer operation handlers.
//!
//! Contains handlers for remote file system operations:
//! - Upload operations (local → remote)

use std::path::{Path, PathBuf};

use crate::PanelExt;

use super::App;

impl App {
    /// Handle pending upload operation from Editor (regular Ctrl+S save of remote file)
    pub(super) fn handle_pending_upload(
        &mut self,
        temp_path: PathBuf,
        remote_path: termide_vfs::VfsPath,
        vfs_manager: std::sync::Arc<termide_vfs::VfsManager>,
    ) {
        self.queue_remote_editor_upload(temp_path, remote_path, vfs_manager, None);
    }

    /// The connection to upload the editor of `editor_path` over: its own
    /// `manager`, or that of a file manager connected to the same server
    /// since the editor was restored or its own connection closed.
    ///
    /// Without one, a file manager opens on the file's folder, which connects
    /// and asks for a password or a host key as always; the edits are unsaved
    /// again meanwhile, `None` is returned and the user told to save again.
    pub(super) fn connected_manager(
        &mut self,
        editor_path: &Path,
        remote_path: &termide_vfs::VfsPath,
        manager: std::sync::Arc<termide_vfs::VfsManager>,
    ) -> Option<std::sync::Arc<termide_vfs::VfsManager>> {
        if remote_path.container().is_some() || manager.is_connected(remote_path) {
            return Some(manager);
        }
        let connected = self
            .layout_manager
            .iter_all_panels_mut()
            .filter_map(|panel| panel.as_file_manager_mut())
            .map(|fm| fm.vfs_manager_arc())
            .find(|manager| manager.is_connected(remote_path));
        if let Some(manager) = connected {
            if let Some(editor) = self.editor_with_path_mut(editor_path) {
                editor.set_vfs_manager(manager.clone());
            }
            return Some(manager);
        }

        if let Some(editor) = self.editor_with_path_mut(editor_path) {
            editor.upload_failed();
        }
        let folder = remote_path.parent().unwrap_or_else(|| remote_path.clone());
        match termide_panel_file_manager::FileManager::new_with_vfs_url(
            &folder.to_url_string(),
            manager,
        ) {
            Ok(file_manager) => {
                self.add_panel(Box::new(file_manager));
                self.auto_save_layout();
                // A dialog: the panel clears the status bar once it has
                // listed the folder.
                let t = termide_i18n::t();
                let lines = vec![(String::new(), t.editor_server_not_connected().to_string())];
                self.state
                    .show_message_modal(termide_modal::ActiveModal::Info(Box::new(
                        termide_modal::InfoModal::new(t.modal_error_title(), lines),
                    )));
            }
            Err(e) => {
                self.show_error_modal(termide_i18n::t().op_upload_failed_fmt(&e.to_string()));
            }
        }
        None
    }

    /// Set the "uploading" flag of the editor of `path`, else of the active
    /// editor.
    pub(super) fn set_editor_uploading(&mut self, path: &Path, uploading: bool) {
        if let Some(editor) = self.editor_with_path_mut(path) {
            editor.set_uploading(uploading);
        } else if let Some(editor) = self
            .layout_manager
            .active_panel_mut()
            .and_then(|panel| panel.as_editor_mut())
        {
            editor.set_uploading(uploading);
        }
    }

    /// The editor whose file (the local copy of a remote file) is `path`.
    pub(super) fn editor_with_path_mut(
        &mut self,
        path: &Path,
    ) -> Option<&mut termide_panel_editor::Editor> {
        self.layout_manager
            .iter_all_panels_mut()
            .filter_map(|panel| panel.as_editor_mut())
            .find(|editor| editor.file_path() == Some(path))
    }

    /// Finish the lookups of remote editors' files on their servers that
    /// ended: record the time after an upload, and before one ask whether
    /// to overwrite a file changed on the server since it was downloaded
    /// or last uploaded, or else upload. Polled on the tick.
    pub(super) fn check_remote_stats(&mut self) {
        if self.state.remote_stats.is_empty() {
            return;
        }
        for finished in self.state.remote_stats.take_finished() {
            self.state.needs_redraw = true;
            let crate::remote_stats::FinishedStat {
                editor_path,
                server_mtime,
                then,
            } = finished;
            match then {
                crate::remote_stats::StatThen::Rebase => {
                    if let Some(editor) = self.editor_with_path_mut(&editor_path) {
                        editor.set_remote_mtime(server_mtime);
                    }
                }
                crate::remote_stats::StatThen::Upload(upload) => {
                    self.finish_save_check(&editor_path, server_mtime, upload);
                }
            }
        }
        if self.state.remote_stats.has_waiting() {
            let layout = &mut self.layout_manager;
            self.state.remote_stats.start_waiting(|path| {
                layout
                    .iter_all_panels_mut()
                    .filter_map(|panel| panel.as_editor_mut())
                    .find(|editor| editor.file_path() == Some(path))
                    .and_then(|editor| editor.start_server_stat())
            });
        }
    }

    /// The check before the upload of the editor with local copy
    /// `editor_path` is done: when the file changed on the server since it
    /// was downloaded or last uploaded, ask whether to overwrite it instead
    /// of doing so unseen. The edits are unsaved again meanwhile, so
    /// declining keeps them and closing still asks. Otherwise upload.
    fn finish_save_check(
        &mut self,
        editor_path: &Path,
        server_mtime: Option<std::time::SystemTime>,
        upload: crate::remote_stats::SaveUpload,
    ) {
        let changed = self.editor_with_path_mut(editor_path).and_then(|editor| {
            crate::remote_stats::changed_on_server(editor.remote_mtime(), server_mtime)
        });
        let Some(server_mtime) = changed else {
            if !upload.temp_path.exists() {
                // The editor closed during the check and took its copy along.
                log::info!(
                    "Save of {} dropped: its local copy is gone",
                    upload.remote_path.log_safe_key()
                );
                return;
            }
            let crate::remote_stats::SaveUpload {
                temp_path,
                remote_path,
                vfs_manager,
                close_after,
            } = upload;
            self.start_editor_upload(temp_path, remote_path, vfs_manager, close_after);
            return;
        };
        if let Some(editor) = self.editor_with_path_mut(editor_path) {
            editor.upload_failed();
        }
        let t = termide_i18n::t();
        let modal = termide_modal::ConfirmModal::new(
            t.editor_close_external(),
            t.editor_remote_changed_question(),
        )
        .defaulting_to_no();
        // The check ran in the background: a question opened meanwhile
        // keeps the screen and this one waits its turn.
        self.state.ask_when_free(
            termide_state::PendingAction::OverwriteRemoteSave {
                editor_path: editor_path.to_path_buf(),
                server_mtime,
                close_after: upload.close_after.is_some(),
            },
            termide_modal::ActiveModal::Confirm(Box::new(modal)),
        );
    }

    /// The user chose to overwrite the newer file on the server: take its
    /// time as the base, save again and upload.
    pub(super) fn overwrite_remote_save(
        &mut self,
        editor_path: PathBuf,
        server_mtime: std::time::SystemTime,
        close_after: bool,
    ) {
        let Some(editor) = self.editor_with_path_mut(&editor_path) else {
            return;
        };
        editor.set_remote_mtime(Some(server_mtime));
        match editor.save() {
            Ok(Some((temp_path, remote_path, vfs_manager))) => {
                self.queue_remote_editor_upload(
                    temp_path,
                    remote_path,
                    vfs_manager,
                    close_after.then_some(editor_path),
                );
            }
            Ok(None) => {}
            Err(e) => {
                self.show_error_modal(termide_i18n::t().status_error_save(&e.to_string()));
            }
        }
    }

    /// After the editor's upload succeeded: its next save is checked
    /// against the server's new time, read in the background. A save
    /// meanwhile waits for it before its own check.
    pub(super) fn refresh_editor_remote_mtime(&mut self, editor_path: &Path) {
        let waits = self.state.remote_stats.has_editor(editor_path);
        let Some(editor) = self.editor_with_path_mut(editor_path) else {
            return;
        };
        if !editor.is_remote() {
            return;
        }
        let stat = if waits {
            None
        } else {
            editor.start_server_stat()
        };
        self.state.remote_stats.push(
            editor_path.to_path_buf(),
            crate::remote_stats::StatThen::Rebase,
            || stat,
        );
    }
}
