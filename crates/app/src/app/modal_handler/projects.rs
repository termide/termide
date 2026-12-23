//! The answers about projects and bookmarks.

use anyhow::Result;
use termide_state::PendingAction;

use super::super::App;

impl App {
    /// Act on the answer `value` to `action`, a project or bookmark prompt.
    pub(super) fn project_result(
        &mut self,
        action: PendingAction,
        value: termide_modal::ModalOutput,
    ) -> Result<()> {
        match action {
            PendingAction::SwitchProject => {
                self.handle_switch_project(value)?;
            }
            PendingAction::CloseProject { root, from } => {
                if value.get::<bool>().copied().unwrap_or(false) {
                    self.close_project(&root, from)?;
                } else {
                    self.return_to_projects(from)?;
                }
            }
            PendingAction::TransferProject { root, copy, from } => {
                match value.get::<String>().cloned() {
                    Some(input) => self.handle_transfer_project_input(root, copy, &input, from)?,
                    None => self.return_to_projects(from)?,
                }
            }
            PendingAction::ConfirmProjectMove { root, target, from } => {
                if value.get::<bool>().copied().unwrap_or(false) {
                    self.start_project_transfer(root, target, false)?;
                } else {
                    self.return_to_projects(from)?;
                }
            }
            PendingAction::NewProject => {
                self.handle_new_project_result(value)?;
            }
            PendingAction::DeleteProject { path, from } => {
                // A confirmation when the project has no agent sessions,
                // else a choice: with them, without them, or cancel.
                let sessions = match (value.get::<bool>(), value.get::<usize>()) {
                    (Some(true), _) | (_, Some(1)) => Some(false),
                    (_, Some(0)) => Some(true),
                    _ => None,
                };
                match sessions {
                    Some(sessions) => self.handle_delete_project(&path, sessions, from)?,
                    None => self.return_to_projects(from)?,
                }
            }
            PendingAction::DeleteBookmark {
                path,
                is_project,
                group,
                selected,
            } => {
                if value.get::<bool>().copied().unwrap_or(false) {
                    if is_project {
                        if let Some(ref mut proj) = self.state.project_bookmarks {
                            proj.remove_in_group(&path, group.as_deref());
                            let proj_dir = self.state.project_root.join(".termide");
                            if let Err(e) = proj.save_to_dir(&proj_dir) {
                                self.state.set_error(
                                    termide_i18n::t()
                                        .bookmarks_save_project_failed_fmt(&e.to_string()),
                                );
                            }
                        }
                    } else {
                        self.state
                            .bookmarks
                            .remove_in_group(&path, group.as_deref());
                        self.state.save_bookmarks();
                    }
                }
                self.reopen_bookmarks_menu(group, is_project, selected);
            }
            PendingAction::DeleteBookmarkGroup {
                group,
                is_project,
                selected,
            } => {
                if value.get::<bool>().copied().unwrap_or(false) {
                    if is_project {
                        if let Some(ref mut proj) = self.state.project_bookmarks {
                            proj.remove_group(&group);
                            let proj_dir = self.state.project_root.join(".termide");
                            if let Err(e) = proj.save_to_dir(&proj_dir) {
                                self.state.set_error(
                                    termide_i18n::t()
                                        .bookmarks_save_project_failed_fmt(&e.to_string()),
                                );
                            }
                        }
                    } else {
                        self.state.bookmarks.remove_group(&group);
                        self.state.save_bookmarks();
                    }
                }
                self.reopen_bookmarks_menu(None, false, selected);
            }
            PendingAction::EditBookmark {
                original_path,
                original_group,
                was_project,
                selected,
                ..
            } => {
                use termide_modal::BookmarkAddResult;
                let result_group = value
                    .get::<BookmarkAddResult>()
                    .and_then(|r| r.group.clone());
                let result_is_project = value
                    .get::<BookmarkAddResult>()
                    .is_some_and(|r| r.is_project);
                let result_path = value.get::<BookmarkAddResult>().map(|r| r.path.clone());
                if let Some(err) = self.handle_edit_bookmark_result(
                    value,
                    &original_path,
                    original_group.as_deref(),
                    was_project,
                )? {
                    self.show_bookmark_error(&err);
                } else if let Some(path) = result_path {
                    let back = super::super::vault::BookmarkReturn {
                        group: result_group.clone(),
                        is_project: result_is_project,
                        selected,
                        to_menu: true,
                    };
                    if self.offer_bookmark_password_move(&path, back) {
                        return Ok(());
                    }
                }
                self.reopen_bookmarks_menu(result_group, result_is_project, selected);
            }
            PendingAction::RelinkProject { root, from } => {
                match value.get::<std::path::PathBuf>().cloned() {
                    Some(target) => self.relink_project(root, target, from)?,
                    None => self.return_to_projects(from)?,
                }
            }
            // Add bookmark
            PendingAction::AddBookmark {
                from_menu,
                selected,
                ..
            } => {
                use termide_modal::BookmarkAddResult;
                let result_group = value
                    .get::<BookmarkAddResult>()
                    .and_then(|r| r.group.clone());
                let result_is_project = value
                    .get::<BookmarkAddResult>()
                    .is_some_and(|r| r.is_project);
                let result_path = value.get::<BookmarkAddResult>().map(|r| r.path.clone());
                if let Some(err) = self.handle_add_bookmark_result(value)? {
                    self.show_bookmark_error(&err);
                } else if let Some(path) = result_path {
                    if !from_menu {
                        // No menu comes back to list the new bookmark.
                        self.state
                            .set_info(termide_i18n::t().bookmarks_added().to_string());
                    }
                    let back = super::super::vault::BookmarkReturn {
                        group: result_group.clone(),
                        is_project: result_is_project,
                        selected,
                        to_menu: from_menu,
                    };
                    if self.offer_bookmark_password_move(&path, back) {
                        return Ok(());
                    }
                }
                if from_menu {
                    self.reopen_bookmarks_menu(result_group, result_is_project, selected);
                }
            }
            PendingAction::RenameBookmark {
                path,
                group,
                is_project,
                selected,
            } => {
                if let Some(new_name) = value.get::<String>() {
                    if !new_name.is_empty() {
                        let config = if is_project {
                            self.state.project_bookmarks.as_mut()
                        } else {
                            Some(&mut self.state.bookmarks)
                        };
                        if let Some(config) = config {
                            if let Some(bm) = config.find_mut(&path) {
                                bm.description = Some(new_name.clone());
                            }
                            if let Err(e) = config.save() {
                                self.state.set_error(
                                    termide_i18n::t().bookmarks_save_failed_fmt(&e.to_string()),
                                );
                            }
                        }
                    }
                }
                self.reopen_bookmarks_menu(group, is_project, selected);
            }
            _ => unreachable!("handle_modal_result dispatches only this area here"),
        }
        Ok(())
    }
}
