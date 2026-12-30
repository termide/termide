//! Copy/move entry points and remote transfer setup for batch operations.

// Note: PanelExt is used for FileManager batch operations (copy/move/delete/rename).

use anyhow::Result;
use std::path::PathBuf;

use super::super::App;
use super::batch_handler::{make_copy_or_move_request, name_is_not_utf8, source_name};
use super::remote_destination::{AfterResolve, RemoteToRemoteCopy};
use crate::state::{
    ActiveModal, BatchOperation, BatchOperationType, PendingAction, SourceLocation,
};
use crate::PanelExt;
use termide_file_ops::{OperationPath, OperationRequest};
use termide_modal::ConflictModal;
use termide_ui::path_utils;
use termide_vfs::VfsPath;

impl App {
    pub(in crate::app::modal) fn resolve_local_destination_input(
        &mut self,
        target_directory: Option<&PathBuf>,
        dest_str: &str,
    ) -> Option<(PathBuf, bool)> {
        let base_dir = if let Some(target_dir) = target_directory {
            target_dir.clone()
        } else if let Some(panel) = self.layout_manager.active_panel_mut() {
            if let Some(fm) = panel.as_file_manager_mut() {
                fm.get_current_directory()
            } else {
                log::error!("Active panel is not FileManager");
                return None;
            }
        } else {
            log::error!("No active panel found");
            return None;
        };

        Some(path_utils::resolve_local_destination_input(
            &base_dir, dest_str,
        ))
    }

    /// Parse a VFS URL, logging and setting error on failure.
    fn parse_remote_url(&mut self, remote_url: &str) -> Option<VfsPath> {
        match termide_vfs::parse_vfs_url(remote_url) {
            Ok(path) => Some(path),
            Err(e) => {
                log::error!("Invalid remote URL '{}': {}", remote_url, e);
                self.show_error_modal(termide_i18n::t().fv_invalid_remote_url_fmt(&e.to_string()));
                None
            }
        }
    }

    /// Common method for handling file operations (Copy/Move)
    fn handle_file_operation(
        &mut self,
        operation_type: BatchOperationType,
        sources: Vec<PathBuf>,
        source_location: SourceLocation,
        target_directory: Option<PathBuf>,
        value: termide_modal::ModalOutput,
    ) -> Result<()> {
        // Extract destination string first to check if it's a remote URL
        let destination_str: Option<String> = if let Some(confirmed) = value.get::<bool>() {
            if !confirmed {
                return Ok(()); // Operation cancelled by user
            }
            // Use target_directory as string for Ctrl+V confirmation
            target_directory.as_ref().map(|p| p.display().to_string())
        } else if let Some(s) = value.get::<String>() {
            Some(s.clone())
        } else {
            return Ok(()); // Invalid response type
        };

        let Some(mut dest_str) = destination_str else {
            return Ok(());
        };

        // If the user typed a bare relative name (e.g. "newname.txt" from
        // the rename modal) while the source panel is remote, the value
        // alone is not a VFS URL. Join it with the remote `target_directory`
        // URL so the downstream `is_vfs_url` check sees the full URL and
        // routes through the remote ops path — otherwise the operation
        // falls through to local fs and creates surprises like a local
        // directory named after the new file.
        if let Some(td) = target_directory.as_ref() {
            let td_str = td.display().to_string();
            if termide_vfs::is_vfs_url(&td_str) && !termide_vfs::is_vfs_url(&dest_str) {
                let base = td_str.trim_end_matches('/');
                // The typed name is plain text; the URL is percent-encoded.
                let tail = termide_vfs::encode_url_path(dest_str.trim_start_matches('/'));
                dest_str = format!("{base}/{tail}");
            }
        }

        // Check if destination is a remote VFS URL (e.g., sftp://user@host/path)
        if termide_vfs::is_vfs_url(&dest_str) {
            if let SourceLocation::Vfs { manager, directory } = source_location {
                return self.start_remote_to_remote_operation(
                    operation_type,
                    sources,
                    &dest_str,
                    manager,
                    directory,
                );
            }
            // Local-to-remote upload
            return self.start_upload_operation(operation_type, sources, &dest_str);
        }

        let Some((absolute_destination, destination_is_directory)) =
            self.resolve_local_destination_input(target_directory.as_ref(), &dest_str)
        else {
            return Ok(());
        };

        // Create and start batch operation
        let batch_op = BatchOperation::new(operation_type, sources, absolute_destination)
            .with_destination_directory(destination_is_directory)
            .with_source_location(source_location);

        // Refuse up front rather than fail midway through a batch.
        let single = batch_op.sources.len() == 1;
        if let Some(source) = batch_op.sources.iter().find(|source| {
            !batch_op.source_is_remote(source)
                && termide_file_ops::destination_overlap(
                    source,
                    &path_utils::resolve_batch_destination_path(
                        source,
                        &batch_op.destination,
                        single,
                        batch_op.destination_is_directory,
                    ),
                ) == termide_file_ops::DestinationOverlap::InsideSource
        }) {
            let message = termide_i18n::t().fm_copy_into_itself(&source_name(source));
            self.show_error_modal(message);
            return Ok(());
        }

        self.process_batch_operation(batch_op);
        Ok(())
    }

    /// Start upload operation for local-to-remote file transfer
    fn start_upload_operation(
        &mut self,
        operation_type: BatchOperationType,
        sources: Vec<PathBuf>,
        remote_url: &str,
    ) -> Result<()> {
        if sources.is_empty() {
            return Ok(());
        }

        // A name that is not UTF-8 has no faithful form on the server:
        // lossily, two such names could land on one remote file.
        if let Some(bad) = sources.iter().find(|s| name_is_not_utf8(s)) {
            log::error!(
                "Not uploading {}: its name is not valid UTF-8",
                bad.display()
            );
            self.show_error_modal(
                termide_i18n::t().op_name_not_utf8_fmt(&bad.display().to_string()),
            );
            return Ok(());
        }

        // Parse the remote URL
        let remote_path = match self.parse_remote_url(remote_url) {
            Some(path) => path,
            None => return Ok(()),
        };

        // Find the destination panel that is connected to this remote
        let (vfs_manager, connected_path) = match self.find_connected_vfs_manager(&remote_path) {
            Some(result) => result,
            None => {
                log::error!(
                    "No active connection to remote host: {}",
                    remote_path.log_safe_key()
                );
                self.show_error_modal(termide_i18n::t().remote_no_connection().to_string());
                return Ok(());
            }
        };

        // Normalize remote_path to use connection info from the connected panel
        // (user URL may omit username/port that were resolved from SSH config)
        let remote_path = Self::vfs_path_with_connection(&connected_path, remote_path.path);

        // Where the first file lands is asked of the server in the
        // background; `continue_upload_operation` carries on.
        let src_name = source_name(&sources[0]);
        let into_directory = sources.len() > 1 || remote_url.ends_with('/');
        self.resolve_remote_dest_then(
            vfs_manager.clone(),
            remote_path,
            src_name,
            into_directory,
            AfterResolve::FirstUpload {
                operation_type,
                sources,
                remote_url: remote_url.to_string(),
                vfs_manager,
            },
        );
        Ok(())
    }

    /// The first file of an upload from the local disk, its destination on
    /// the server resolved: ask about a taken name, or start the upload.
    pub(in crate::app::modal) fn continue_upload_operation(
        &mut self,
        operation_type: BatchOperationType,
        sources: Vec<PathBuf>,
        remote_url: &str,
        vfs_manager: std::sync::Arc<termide_vfs::VfsManager>,
        final_remote: VfsPath,
        dest_exists: bool,
    ) {
        use crate::state::OperationType;

        let is_move = operation_type == BatchOperationType::Move;
        let total_files = sources.len();
        let source = sources[0].clone();

        if dest_exists {
            // Show conflict modal
            let remaining = sources.len().saturating_sub(1);
            let modal = ConflictModal::new(
                &source,
                &PathBuf::from(final_remote.to_url_string()),
                remaining,
            );
            self.state.pending_action = Some(PendingAction::ContinueBatchOperation {
                operation: BatchOperation::new(operation_type, sources, PathBuf::from(remote_url))
                    .with_source_location(SourceLocation::Local),
            });
            self.state.active_modal = Some(ActiveModal::Conflict(Box::new(modal)));
            return;
        }

        // Determine operation type for display
        let op_type = if is_move {
            OperationType::MoveUpload
        } else {
            OperationType::CopyUpload
        };

        // Extract display strings before moving values
        let source_display = source.display().to_string();
        let dest_display = final_remote.to_url_string();
        let current_target = final_remote.clone();

        // Create upload operation request
        let request = OperationRequest::upload(source.clone(), final_remote);

        // Store batch upload state for continuation
        self.state.batch.pending_upload = Some(crate::state::PendingBatchUpload {
            all_sources: sources,
            current_index: 0,
            dest_base_url: remote_url.to_string(),
            vfs_manager: vfs_manager.clone(),
            is_move,
            current_source: source,
            current_remote_target: Some(current_target),
            operation_id: None,
        });

        // Start tracked upload operation (opens Operations panel)
        match self.start_tracked_operation(
            request,
            vfs_manager,
            crate::state::TrackedOperation {
                op_type,
                source: source_display,
                dest: dest_display,
                total_files,
                total_bytes: 0, // bytes will be updated during progress
            },
        ) {
            Ok(operation_id) => {
                if let Some(upload) = &mut self.state.batch.pending_upload {
                    upload.operation_id = Some(operation_id);
                }
                // Store operation ID for pause/resume
                self.state.active_operation_id = Some(operation_id);
            }
            Err(e) => {
                log::error!("Failed to start upload operation: {}", e);
                self.state.batch.pending_upload = None;
                self.show_error_modal(termide_i18n::t().op_upload_failed_fmt(&e.to_string()));
            }
        }
    }

    /// A file of a batch upload whose name is taken on the server: the rest
    /// of the batch, from that file on, becomes a batch operation waiting on
    /// the conflict dialog, as the first file's conflict does.
    pub(in crate::app) fn ask_about_upload_conflict(
        &mut self,
        upload: crate::state::PendingBatchUpload,
        source: PathBuf,
        remote: &VfsPath,
    ) {
        let operation_type = if upload.is_move {
            BatchOperationType::Move
        } else {
            BatchOperationType::Copy
        };
        let mut operation = BatchOperation::new(
            operation_type,
            upload.all_sources,
            PathBuf::from(upload.dest_base_url),
        )
        .with_source_location(SourceLocation::Local);
        for _ in 0..upload.current_index {
            operation.advance();
        }
        let remaining = operation
            .sources
            .len()
            .saturating_sub(operation.current_index + 1);
        let modal = ConflictModal::new(&source, &PathBuf::from(remote.to_url_string()), remaining);
        self.state.close_modal();
        self.state.pending_action = Some(PendingAction::ContinueBatchOperation { operation });
        self.state.active_modal = Some(ActiveModal::Conflict(Box::new(modal)));
    }

    /// The next file of a batch upload, the one before it done: ask the
    /// server in the background whether `final_remote` is taken, then ask
    /// about it or upload.
    pub(in crate::app) fn check_next_upload_destination(
        &mut self,
        upload: crate::state::PendingBatchUpload,
        next_source: PathBuf,
        final_remote: VfsPath,
    ) {
        self.check_remote_dest_then(
            upload.vfs_manager.clone(),
            final_remote,
            AfterResolve::NextUpload {
                upload,
                next_source,
            },
        );
    }

    /// Upload the next file of a batch upload to `final_remote`, free.
    pub(in crate::app::modal) fn start_next_batch_upload(
        &mut self,
        mut upload: crate::state::PendingBatchUpload,
        next_source: PathBuf,
        final_remote: VfsPath,
    ) {
        let next_remote_target = final_remote.clone();
        let request = OperationRequest::upload(next_source.clone(), final_remote);
        upload.current_source = next_source;
        upload.current_remote_target = Some(next_remote_target);

        match self
            .state
            .start_operation_now(request, upload.vfs_manager.clone())
        {
            Ok(next_id) => {
                // Put back for the next file
                upload.operation_id = Some(next_id);
                self.state.batch.pending_upload = Some(upload);
            }
            Err(e) => {
                log::error!("Failed to start next upload: {}", e);
                self.state.close_modal();
                self.show_error_modal(termide_i18n::t().op_upload_failed_fmt(&e.to_string()));
            }
        }
    }

    /// Start a copy/move between servers, or on one.
    ///
    /// Sources are server-side absolute paths on the connection of
    /// `source_directory`, reached through `source_manager`. The destination
    /// is a VFS URL like `sftp://user@host/path/`, on that connection or on
    /// the one of another open panel. `CrossProtocolWorker::RemoteToRemote`
    /// downloads to temp then uploads.
    fn start_remote_to_remote_operation(
        &mut self,
        operation_type: BatchOperationType,
        sources: Vec<PathBuf>,
        remote_url: &str,
        source_manager: std::sync::Arc<termide_vfs::VfsManager>,
        source_directory: termide_vfs::VfsPath,
    ) -> Result<()> {
        if sources.is_empty() {
            return Ok(());
        }

        let parsed_dest = match self.parse_remote_url(remote_url) {
            Some(path) => path,
            None => return Ok(()),
        };

        let Some((vfs_manager, remote_dest)) =
            self.destination_beside_source(&source_manager, &source_directory, parsed_dest)
        else {
            self.show_error_modal(termide_i18n::t().remote_no_connection().to_string());
            return Ok(());
        };

        // The request below carries one entry; several go one by one through
        // the batch, which asks the server about each destination.
        if sources.len() > 1 {
            let operation = BatchOperation::new(operation_type, sources, PathBuf::from(remote_url))
                .with_source_location(SourceLocation::Vfs {
                    manager: source_manager,
                    directory: source_directory,
                });
            self.process_batch_operation(operation);
            return Ok(());
        }

        // Build VFS source path from the server-side PathBuf
        let src_name = source_name(&sources[0]);
        let vfs_source = source_directory.with_path(&sources[0]);

        // Where it lands is asked of the server in the background;
        // `continue_remote_to_remote_operation` carries on.
        self.resolve_remote_dest_then(
            vfs_manager.clone(),
            remote_dest,
            src_name,
            remote_url.ends_with('/'),
            AfterResolve::RemoteToRemote(RemoteToRemoteCopy {
                operation_type,
                sources,
                remote_url: remote_url.to_string(),
                vfs_manager,
                source_manager,
                source_directory,
                vfs_source,
            }),
        );
        Ok(())
    }

    /// A remote-to-remote copy/move of a single entry, its destination
    /// resolved: ask about a taken name, or start it.
    pub(in crate::app::modal) fn continue_remote_to_remote_operation(
        &mut self,
        copy: RemoteToRemoteCopy,
        vfs_dest: VfsPath,
        dest_exists: bool,
    ) {
        let RemoteToRemoteCopy {
            operation_type,
            sources,
            remote_url,
            vfs_manager,
            source_manager,
            source_directory,
            vfs_source,
        } = copy;
        let remote_url = remote_url.as_str();
        use crate::state::OperationType;

        let is_move = operation_type == BatchOperationType::Move;
        let total_files = sources.len();
        let source = &sources[0];

        // Onto itself is no conflict: the worker gives a copy a fresh name.
        if dest_exists && vfs_dest != vfs_source {
            // Show conflict modal
            let remaining = sources.len().saturating_sub(1);
            let modal =
                ConflictModal::new(source, &PathBuf::from(vfs_dest.to_url_string()), remaining);
            self.state.pending_action = Some(PendingAction::ContinueBatchOperation {
                operation: BatchOperation::new(operation_type, sources, PathBuf::from(remote_url))
                    .with_source_location(SourceLocation::Vfs {
                        manager: source_manager,
                        directory: source_directory,
                    }),
            });
            self.state.active_modal = Some(ActiveModal::Conflict(Box::new(modal)));
            return;
        }

        let op_type = if is_move {
            OperationType::Move
        } else {
            OperationType::Copy
        };

        // Extract display strings before moving values into the request
        let source_url = vfs_source.to_url_string();
        let dest_url = vfs_dest.to_url_string();

        // Create remote-to-remote copy/move request
        let request = make_copy_or_move_request(
            OperationPath::Remote(vfs_source),
            OperationPath::Remote(vfs_dest),
            is_move,
        );

        match self.start_tracked_operation(
            request,
            vfs_manager,
            crate::state::TrackedOperation {
                op_type,
                source: source_url,
                dest: dest_url,
                total_files,
                total_bytes: 0,
            },
        ) {
            Ok(operation_id) => {
                self.state.active_operation_id = Some(operation_id);
            }
            Err(e) => {
                log::error!("Failed to start remote copy operation: {}", e);
                self.show_error_modal(termide_i18n::t().remote_copy_failed_fmt(&e.to_string()));
            }
        }
    }

    /// Where a transfer from `source` to `destination` goes: a manager that
    /// reaches both, and the destination on the connection it is reached
    /// through (the typed URL may omit a user or port resolved from the SSH
    /// config). None when no panel is connected to the destination.
    pub(in crate::app::modal) fn destination_beside_source(
        &self,
        source_manager: &std::sync::Arc<termide_vfs::VfsManager>,
        source: &VfsPath,
        destination: VfsPath,
    ) -> Option<(std::sync::Arc<termide_vfs::VfsManager>, VfsPath)> {
        let panel = self.find_connected_vfs_manager(&destination);
        let reached = reach_both(source_manager, source, &destination, panel);
        if reached.is_none() {
            log::error!(
                "No active connection to remote host: {}",
                destination.log_safe_key()
            );
        }
        reached
    }

    /// Find VFS manager from an existing connected FileManager panel: the
    /// one on that very connection, else one it may stand for with its user
    /// left out. Returns None if no panel is connected to the target remote.
    /// Also returns the panel's VfsPath for connection info normalization.
    pub(in crate::app::modal) fn find_connected_vfs_manager(
        &self,
        remote_path: &termide_vfs::VfsPath,
    ) -> Option<(
        std::sync::Arc<termide_vfs::VfsManager>,
        termide_vfs::VfsPath,
    )> {
        let panels = || {
            self.layout_manager
                .panel_groups
                .iter()
                .flat_map(|group| group.panels())
                .filter_map(|panel| panel.downcast_ref::<termide_panel_file_manager::FileManager>())
                .filter(|fm| fm.is_remote())
        };
        let key = remote_path.connection_key();
        let on = |fm: &&termide_panel_file_manager::FileManager| {
            fm.vfs_state().current_path().connection_key() == key
        };
        let like = |fm: &&termide_panel_file_manager::FileManager| {
            fm.vfs_state().current_path().same_connection(remote_path)
        };
        let fm = panels().find(on).or_else(|| panels().find(like))?;
        let vfs = fm.vfs_state();
        Some((vfs.manager_arc(), vfs.current_path().clone()))
    }

    /// Handle file copying
    pub(in crate::app) fn handle_copy_path(
        &mut self,
        sources: Vec<PathBuf>,
        source_location: SourceLocation,
        target_directory: Option<PathBuf>,
        create_symlink: bool,
        create_relative_symlink: bool,
        value: termide_modal::ModalOutput,
    ) -> Result<()> {
        if create_symlink {
            return self.handle_create_symlinks(
                sources,
                target_directory,
                create_relative_symlink,
                value,
            );
        }
        self.handle_file_operation(
            BatchOperationType::Copy,
            sources,
            source_location,
            target_directory,
            value,
        )
    }

    /// Handle file moving
    pub(in crate::app) fn handle_move_path(
        &mut self,
        sources: Vec<PathBuf>,
        source_location: SourceLocation,
        target_directory: Option<PathBuf>,
        value: termide_modal::ModalOutput,
    ) -> Result<()> {
        self.handle_file_operation(
            BatchOperationType::Move,
            sources,
            source_location,
            target_directory,
            value,
        )
    }
}

/// What `destination_beside_source` finds, `panel` being the connection a
/// panel holds to `destination`. The source's own connection serves when it
/// is the very one named, or may be and no panel is on the one named.
fn reach_both(
    source_manager: &std::sync::Arc<termide_vfs::VfsManager>,
    source: &VfsPath,
    destination: &VfsPath,
    panel: Option<(std::sync::Arc<termide_vfs::VfsManager>, VfsPath)>,
) -> Option<(std::sync::Arc<termide_vfs::VfsManager>, VfsPath)> {
    let exact = |path: &VfsPath| path.connection_key() == destination.connection_key();
    let panel_is_exact = panel.as_ref().is_some_and(|(_, path)| exact(path));
    if exact(source) || (source.same_connection(destination) && !panel_is_exact) {
        let destination = source.with_path(&destination.path);
        return Some((source_manager.clone(), destination));
    }
    let (manager, connection) = panel?;
    let joined = termide_vfs::VfsManager::joined(source_manager, &manager);
    Some((
        std::sync::Arc::new(joined),
        connection.with_path(&destination.path),
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use termide_vfs::{VfsManager, VfsProtocol};

    use super::*;

    /// A copy from one server to another goes to the server its URL names,
    /// never to the same path on the one it comes from.
    #[test]
    fn a_destination_stays_on_the_server_it_names() {
        let at = |host: &str, path: &str| VfsPath::remote(VfsProtocol::Sftp, host, path);
        let source = at("one", "/src").with_username("me");
        let (here, there) = (Arc::new(VfsManager::new()), Arc::new(VfsManager::new()));
        let other = at("two", "/open").with_username("root");

        let (_, dest) = reach_both(
            &here,
            &source,
            &at("two", "/dst"),
            Some((there.clone(), other.clone())),
        )
        .unwrap();
        assert_eq!(dest, other.with_path("/dst"));
        assert!(reach_both(&here, &source, &at("two", "/dst"), None).is_none());

        // The source's own server, its user left out of the URL.
        let (manager, dest) = reach_both(&here, &source, &at("one", "/dst"), None).unwrap();
        assert!(Arc::ptr_eq(&manager, &here));
        assert_eq!(dest, source.with_path("/dst"));

        // Another user there is another connection.
        let admin = at("one", "/").with_username("root");
        let (manager, dest) = reach_both(
            &here,
            &source,
            &admin.with_path("/dst"),
            Some((there, admin.clone())),
        )
        .unwrap();
        assert!(!Arc::ptr_eq(&manager, &here));
        assert_eq!(dest, admin.with_path("/dst"));
    }
}
