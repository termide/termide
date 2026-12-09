//! The answers to file operations: create, delete, save, copy, move, pack and
//! unpack, batch operations and their conflicts.

use anyhow::Result;
use termide_state::PendingAction;

use super::super::App;
use crate::PanelExt;

impl App {
    /// Act on the answer `value` to `action`, a file operation prompt.
    pub(super) fn file_result(
        &mut self,
        action: PendingAction,
        value: termide_modal::ModalOutput,
    ) -> Result<()> {
        match action {
            PendingAction::CreateFile { directory } => {
                self.handle_create_file(directory, value)?;
            }
            PendingAction::ViewPath { base_dir } => {
                self.handle_view_path(base_dir, value)?;
            }
            PendingAction::CreateDirectory { directory } => {
                self.handle_create_directory(directory, value)?;
            }
            PendingAction::DeletePath { paths } => {
                self.handle_delete_path(paths, value, false)?;
            }
            PendingAction::TrashPath { paths } => {
                self.handle_delete_path(paths, value, true)?;
            }
            PendingAction::DeleteRemotePath { paths, vfs_manager } => {
                self.handle_delete_remote_path(paths, vfs_manager, value)?;
            }
            PendingAction::CleanupPartialRemote { path, vfs_manager } => {
                // Confirmed → delete in the background; the tick's
                // `check_remote_move_deletes` logs the outcome and
                // re-lists the file managers once it is done.
                if value.get::<bool>().copied().unwrap_or(false) {
                    let op = vfs_manager.delete(&path);
                    self.state
                        .remote_move_deletes
                        .push(crate::state::RemoteDelete {
                            path,
                            op,
                            kind: crate::state::RemoteDeleteKind::CancelledUpload,
                        });
                }
            }
            PendingAction::SaveFileAs { directory } => {
                self.handle_save_file_as(directory, value)?;
            }
            PendingAction::SaveContentAs { directory, content } => {
                self.handle_save_content_as(directory, content, value)?;
            }
            PendingAction::ConfirmSaveFileAs { path, executable } => {
                self.handle_confirm_save_file_as(path, executable, value)?;
            }
            PendingAction::ConfirmSaveContentAs { path, content } => {
                self.handle_confirm_save_content_as(path, content, value)?;
            }
            PendingAction::SaveBinary => {
                if value.get::<bool>().copied().unwrap_or(false) {
                    if let Some(panel) = self.layout_manager.active_panel_mut() {
                        if let Some(bin) = panel.downcast_mut::<termide_panel_binary::BinaryPanel>()
                        {
                            match bin.save() {
                                Ok(Some(bak)) => {
                                    let name = bak
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_default();
                                    self.state
                                        .set_info(termide_i18n::t().status_saved_backup_fmt(&name))
                                }
                                Ok(None) => {}
                                Err(e) => self.show_error_modal(
                                    termide_i18n::t().status_error_save(&e.to_string()),
                                ),
                            }
                        }
                    }
                }
            }
            PendingAction::CopyPath {
                sources,
                target_directory,
                create_symlink,
                create_relative_symlink,
            } => {
                self.handle_copy_path(
                    sources,
                    target_directory,
                    create_symlink,
                    create_relative_symlink,
                    value,
                )?;
            }
            PendingAction::MovePath {
                sources,
                target_directory,
            } => {
                // A move consumes the cut it came from — pasting the same
                // list again would try to move sources that are already
                // gone. Only on a confirmed Yes: cancelling keeps the cut
                // alive, and only for a matching list, so renaming an
                // unrelated file does not drop a live cut.
                if *value.get::<bool>().unwrap_or(&false) && termide_clipboard::is_cut(&sources) {
                    termide_clipboard::clear_cut();
                }
                self.handle_move_path(sources, target_directory, value)?;
            }
            PendingAction::PackPaths { sources, level } => {
                self.handle_pack_paths(sources, level, value)?;
            }
            PendingAction::UnpackArchives { archives } => {
                self.handle_unpack_archives(archives, value)?;
            }
            PendingAction::ConfirmUnpack { plan } => {
                self.handle_confirm_unpack(plan, value)?;
            }
            PendingAction::UnpackPassword { plan } => {
                self.handle_unpack_password(plan, value)?;
            }
            PendingAction::SelectByMask { select } => {
                if let Some(mask) = value.get::<String>() {
                    if let Some(fm) = self.active_file_manager_mut() {
                        fm.apply_selection_mask(mask, select);
                    }
                }
            }
            PendingAction::ArchivePassword { archive } => {
                if let Some(password) = value.get::<String>() {
                    // To the panel that asked: a question that waited
                    // behind another may show after the focus moved.
                    let asker = self
                        .layout_manager
                        .iter_all_panels_mut()
                        .filter_map(|panel| panel.as_file_manager_mut())
                        .position(|fm| fm.awaits_archive_password(&archive));
                    let fm = match asker {
                        Some(at) => self
                            .layout_manager
                            .iter_all_panels_mut()
                            .filter_map(|panel| panel.as_file_manager_mut())
                            .nth(at),
                        None => self.active_file_manager_mut(),
                    };
                    if let Some(fm) = fm {
                        fm.open_archive_with_password(archive, password.clone());
                    }
                }
            }
            PendingAction::BatchFileOperation { operation } => {
                self.process_batch_operation(operation);
            }
            PendingAction::ContinueBatchOperation { operation } => {
                self.handle_continue_batch_operation(operation, value)?;
            }
            PendingAction::RenameWithPattern {
                operation,
                original_name,
                all,
            } => {
                self.handle_rename_with_pattern(operation, original_name, all, value)?;
            }
            PendingAction::CancelOperation(op_id) => {
                // User confirmed cancelling the background operation.
                if value.get::<bool>().copied().unwrap_or(false) {
                    self.event_cancel_operation(op_id);
                }
            }
            PendingAction::ReplaceInContent { replace_with } => {
                // User confirmed replacing all content-search matches.
                if value.get::<bool>().copied().unwrap_or(false) {
                    self.start_content_replace(&replace_with);
                }
            }
            // Switch active panel's working directory
            PendingAction::SwitchDirectory => {
                self.handle_switch_directory(value)?;
            }
            // Go to path/URL
            PendingAction::GoToPath { current_directory } => {
                self.handle_goto_path(&current_directory, value)?;
            }
            // Handle cancelled copy/move operation cleanup
            PendingAction::CancelCopyCleanup {
                partial_path,
                all_dest_paths,
                is_directory,
                batch_operation,
            } => {
                self.handle_cancel_copy_cleanup(
                    partial_path,
                    all_dest_paths,
                    is_directory,
                    batch_operation,
                    value,
                )?;
            }
            // Change file permissions (applied live via try_apply_permissions_live)
            PendingAction::ChangePermissions { .. } => {}
            // Follow symlink — navigate to target
            PendingAction::FollowSymlink { target_path } => {
                self.handle_follow_symlink(value, &target_path)?;
            }
            // Handle conflict resolution for OperationManager operations
            PendingAction::ResolveOperationConflict { conflict, renamed } => {
                self.handle_resolve_operation_conflict(conflict, renamed, value);
            }
            PendingAction::RenameOperationConflict { conflict } => {
                self.handle_rename_operation_conflict(conflict, value);
            }
            _ => unreachable!("handle_modal_result dispatches only this area here"),
        }
        Ok(())
    }
}
