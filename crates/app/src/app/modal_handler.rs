//! Modal window handling for the application.

use anyhow::Result;
use crossterm::event::KeyCode;

use super::App;
use crate::state::ActiveModal;
use crate::PanelExt;
use termide_modal::ModalResult;
use termide_ui::path_utils;

mod agent;
mod commands;
mod db;
mod editor;
mod files;
mod git;
mod panel_prompts;
mod projects;
mod remote;

impl App {
    /// Handle keyboard event in modal window
    pub(super) fn handle_modal_key(&mut self, key: crossterm::event::KeyEvent) -> Result<()> {
        if self.move_switcher_project(&key) {
            return Ok(());
        }
        // Indicator modals opened from menu: intercept Left/Right/Esc for menu navigation
        if self.state.is_menu_open() {
            let is_resource = self.state.is_resource_modal_open();
            let is_calendar = matches!(self.state.active_modal, Some(ActiveModal::Calendar(_)));

            if is_resource || is_calendar {
                match key.code {
                    KeyCode::Esc => {
                        self.state.close_indicator_modal();
                        self.state.close_menu();
                        return Ok(());
                    }
                    KeyCode::Left if is_resource => {
                        self.state.close_indicator_modal();
                        self.switch_to_prev_menu()?;
                        return Ok(());
                    }
                    KeyCode::Right if is_resource => {
                        self.state.close_indicator_modal();
                        self.switch_to_next_menu()?;
                        return Ok(());
                    }
                    KeyCode::Left if is_calendar => {
                        if let Some(ActiveModal::Calendar(cal)) = &self.state.active_modal {
                            if cal.at_left_edge() {
                                self.state.close_indicator_modal();
                                self.switch_to_prev_menu()?;
                                return Ok(());
                            }
                        }
                        // Not at edge — fall through to calendar's own handler
                    }
                    KeyCode::Right if is_calendar => {
                        if let Some(ActiveModal::Calendar(cal)) = &self.state.active_modal {
                            if cal.at_right_edge() {
                                self.state.close_indicator_modal();
                                self.switch_to_next_menu()?;
                                return Ok(());
                            }
                        }
                    }
                    _ => {} // Other keys — fall through to modal handler
                }
            }
        }

        // Build canonical+raw chord once for the modal handler.
        let chord = termide_core::KeyChord::new(key, &self.normalizer);

        let closes = self
            .state
            .active_modal
            .as_ref()
            .is_some_and(|modal| closes_what_it_opened(modal, &chord, &self.state.config));

        // Get mutable reference to active modal window
        if let Some(modal) = self.state.get_active_modal_mut() {
            // Handle event in corresponding modal window
            let modal_result = if closes {
                Some(ModalResult::Cancelled)
            } else {
                modal.handle_key_erased(chord)?
            };
            // Taken now: the result below may close the modal.
            if let ActiveModal::Settings(settings) = modal {
                self.settings_save = settings.take_save_request().or(self.settings_save.take());
                self.vault
                    .queue_key_changes(settings.take_api_key_changes());
            }

            // If modal window returned result, handle it
            if let Some(result) = modal_result {
                if matches!(modal, ActiveModal::Usage(_)) {
                    return self.finish_usage(result);
                }
                if matches!(modal, ActiveModal::Help(_)) {
                    self.finish_help();
                    return Ok(());
                }
                self.finish_modal(result)?;
            }
        }
        // A button pressed on a checklist leaves it open: handed over now.
        self.deliver_checklist_presses();
        self.flush_settings_save();
        self.try_apply_permissions_live();
        self.fill_usage();
        Ok(())
    }

    /// Close the open modal on its `result` and act on it — one path for the
    /// keyboard and the mouse, so that a click on Cancel or beside the modal
    /// leads where `Esc` does.
    fn finish_modal(&mut self, result: ModalResult<termide_modal::ModalOutput>) -> Result<()> {
        let Some(modal) = self.state.active_modal.as_ref() else {
            return Ok(());
        };
        let result = conflict_dismissal_as_cancel(modal, result);
        // Check modal type before taking state references
        let is_rename_pattern = matches!(modal, ActiveModal::RenamePattern(_));

        // Handle cancellation from RenamePattern - return to ConflictModal
        if is_rename_pattern && matches!(result, ModalResult::Cancelled) {
            // Take operation from pending action and return to ConflictModal
            match self.state.take_pending_action() {
                // A running worker still waits: asked again, not left.
                Some(termide_state::PendingAction::RenameOperationConflict { conflict }) => {
                    self.ask_worker_conflict(conflict, None);
                    return Ok(());
                }
                Some(termide_state::PendingAction::RenameWithPattern { operation, .. }) => {
                    use termide_modal::ConflictModal;

                    if let Some(source) = operation.current_source() {
                        let final_dest = path_utils::resolve_batch_destination_path(
                            source,
                            &operation.destination,
                            operation.sources.len() == 1,
                            operation.destination_is_directory(),
                        );

                        let remaining_items = operation
                            .sources
                            .len()
                            .saturating_sub(operation.current_index + 1);
                        let modal = ConflictModal::new(source, &final_dest, remaining_items);
                        self.state.pending_action =
                            Some(termide_state::PendingAction::ContinueBatchOperation {
                                operation,
                            });
                        self.state.active_modal = Some(ActiveModal::Conflict(Box::new(modal)));
                        return Ok(());
                    }
                }
                _ => {}
            }
        }

        // Return to the menu a deletion was started from on cancel
        if matches!(result, ModalResult::Cancelled) {
            use termide_state::PendingAction;
            if let Some(action) = self.state.pending_action.take() {
                match action {
                    PendingAction::DeleteBookmark {
                        group,
                        is_project,
                        selected,
                        ..
                    }
                    | PendingAction::AddBookmark {
                        from_menu: true,
                        group,
                        is_project,
                        selected,
                    }
                    | PendingAction::EditBookmark {
                        group,
                        is_project,
                        selected,
                        ..
                    } => {
                        self.state.close_modal();
                        self.reopen_bookmarks_menu(group, is_project, selected);
                        return Ok(());
                    }
                    PendingAction::DeleteBookmarkGroup {
                        selected,
                        is_project,
                        ..
                    } => {
                        self.state.close_modal();
                        self.reopen_bookmarks_menu(None, is_project, selected);
                        return Ok(());
                    }
                    PendingAction::DeleteProject { from, .. }
                    | PendingAction::CloseProject { from, .. }
                    | PendingAction::TransferProject { from, .. }
                    | PendingAction::RelinkProject { from, .. }
                    | PendingAction::ConfirmProjectMove { from, .. } => {
                        self.state.close_modal();
                        self.return_to_projects(from)?;
                        return Ok(());
                    }
                    PendingAction::RelinkSessions { .. } => {
                        self.state.close_modal();
                        self.reopen_ai_menu(termide_state::AiSection::Sessions);
                        return Ok(());
                    }
                    PendingAction::Vault => {
                        self.state.close_modal();
                        self.vault_prompt_cancelled();
                        return Ok(());
                    }
                    PendingAction::HostKey { .. } => {
                        self.state.close_modal();
                        self.dismiss_host_key(action);
                        return Ok(());
                    }
                    // A refused quit is answered by the refusal. Keeping
                    // it pending — as before — let a later modal's Enter
                    // run it: a quit dismissed with Esc came back to end
                    // the app when an unrelated report modal closed.
                    PendingAction::QuitApplication => {}
                    // Opened by its key: back to the panel, no menu.
                    PendingAction::AddBookmark { .. } => {}
                    // Settings save as they change; closing is all
                    // that is left of them.
                    PendingAction::Settings => {}
                    // Declined: the edits stay unsaved in the editor.
                    PendingAction::OverwriteRemoteSave { .. } => {}
                    // Dismissed: the panel stays on its last listing.
                    PendingAction::ConnectionLost { .. } => {}
                    other => self.state.pending_action = Some(other),
                }
            }
        }

        self.sync_copy_symlink_flag();
        self.sync_pack_level();
        // Read InputModal checkbox before closing (used by stash push)
        if let Some(termide_modal::ActiveModal::Input(ref modal)) = self.state.active_modal {
            self.state.stash.include_untracked = modal.is_checkbox_checked();
        }
        self.capture_vault_checkbox();
        self.remember_destination(&result);
        self.state.close_modal();
        if let ModalResult::Confirmed(value) = result {
            self.handle_modal_result(value)?;
        }
        Ok(())
    }

    /// Hand the buttons pressed on an open panel checklist to the focused
    /// panel that raised it, the list staying open: the panel acts and
    /// brings the list up to date with a refresh.
    fn deliver_checklist_presses(&mut self) {
        let Some(termide_state::PendingAction::PanelChecklist { action }) =
            self.state.pending_action.as_ref()
        else {
            return;
        };
        let action = action.clone();
        let Some(ActiveModal::Checklist(modal)) = self.state.active_modal.as_mut() else {
            return;
        };
        let pressed = modal.take_pressed();
        if pressed.is_empty() {
            return;
        }
        if let Some(panel) = self.asking_panel_mut() {
            for id in pressed {
                panel.handle_command(termide_core::PanelCommand::ChecklistButton {
                    action: action.clone(),
                    id,
                });
            }
        }
        self.state.needs_redraw = true;
    }

    /// The panel a panel prompt (input, selection, checklist, confirmation)
    /// came from: a view shown over the layout when one is up — it has the
    /// keys — else the focused panel.
    fn asking_panel_mut(&mut self) -> Option<&mut Box<dyn termide_core::Panel>> {
        if self.layout_manager.overlay.is_some() {
            self.layout_manager.overlay.as_mut()
        } else {
            self.layout_manager.active_panel_mut()
        }
    }

    /// Hand a bracketed paste to the open modal; `false` when none is open
    /// and the paste belongs to the active panel.
    pub(super) fn handle_modal_paste(&mut self, text: &str) -> bool {
        paste_into_modal(self.state.get_active_modal_mut(), text)
    }

    /// Handle mouse event in modal window
    pub(super) fn handle_modal_mouse(
        &mut self,
        mouse: crossterm::event::MouseEvent,
        modal_area: ratatui::layout::Rect,
    ) -> Result<()> {
        // Get mutable reference to active modal window
        if let Some(modal) = self.state.get_active_modal_mut() {
            // Handle event in corresponding modal window
            let modal_result = modal.handle_mouse_erased(mouse, modal_area)?;
            // Taken now: the result below may close the modal.
            if let termide_modal::ActiveModal::Settings(settings) = modal {
                self.settings_save = settings.take_save_request().or(self.settings_save.take());
                self.vault
                    .queue_key_changes(settings.take_api_key_changes());
            }

            // If modal window returned result, handle it
            if let Some(result) = modal_result {
                if matches!(modal, termide_modal::ActiveModal::Usage(_)) {
                    return self.finish_usage(result);
                }
                if matches!(modal, termide_modal::ActiveModal::Help(_)) {
                    self.finish_help();
                    return Ok(());
                }
                let result = conflict_dismissal_as_cancel(modal, result);
                // Check if this is a git push/pull action that should keep modal open
                if self.handle_git_push_pull_from_modal(&result)? {
                    return Ok(());
                }

                self.finish_modal(result)?;
            }
        }
        // A button pressed on a checklist leaves it open: handed over now.
        self.deliver_checklist_presses();
        self.flush_settings_save();
        self.try_apply_permissions_live();
        self.fill_usage();
        Ok(())
    }

    /// Answer the connection-lost dialog `ticket` on the file manager that
    /// raised it: a dialog that waited behind another may be answered after
    /// the focus moved to another panel. When that panel is gone the answer
    /// has nothing to act on, and no other panel is reconnected or closed
    /// in its place.
    fn handle_connection_lost_answer(&mut self, ticket: u64, value: termide_modal::ModalOutput) {
        use termide_modal::InfoActionResult;
        let Some(InfoActionResult::Action(id)) = value.get::<InfoActionResult>() else {
            return;
        };
        let asked = |panel: &dyn termide_core::Panel| {
            panel
                .downcast_ref::<termide_panel_file_manager::FileManager>()
                .is_some_and(|fm| fm.raised_connection_question(ticket))
        };
        match id.as_str() {
            "reconnect" | "go_local" => {
                let Some(fm) = self
                    .layout_manager
                    .iter_all_panels_mut()
                    .filter_map(|panel| panel.as_file_manager_mut())
                    .find(|fm| fm.raised_connection_question(ticket))
                else {
                    return;
                };
                if id == "reconnect" {
                    fm.reconnect_remote();
                } else {
                    fm.switch_to_local_home();
                }
            }
            "close" if self.layout_manager.focus_panel_where(asked) => {
                self.close_panel_at_index();
            }
            _ => {}
        }
    }

    /// Answer a host-key question whose dialog was closed without a button
    /// (Esc) as Cancel, so the file manager stops waiting on it; any other
    /// action is handed back.
    fn dismiss_host_key(
        &mut self,
        action: termide_state::PendingAction,
    ) -> Option<termide_state::PendingAction> {
        let Some((url, fingerprint, answer)) = dismissed_host_key(&action) else {
            return Some(action);
        };
        let (url, fingerprint) = (url.to_string(), fingerprint.to_string());
        self.answer_host_key(&url, &fingerprint, answer);
        None
    }

    /// Hand the unknown-host-key answer to the file manager waiting on that
    /// key. Any panel may have raised the question, not only the active one.
    fn answer_host_key(
        &mut self,
        url: &str,
        fingerprint: &str,
        answer: termide_panel_file_manager::HostKeyAnswer,
    ) {
        for panel in self.layout_manager.iter_all_panels_mut() {
            if let Some(fm) = panel.as_file_manager_mut() {
                if fm.answer_host_key(url, fingerprint, answer) {
                    break;
                }
            }
        }
        self.state.needs_redraw = true;
    }

    /// Handle modal window result
    pub(super) fn handle_modal_result(&mut self, value: termide_modal::ModalOutput) -> Result<()> {
        use termide_state::PendingAction;

        if let Some(action) = self.state.take_pending_action() {
            match action {
                PendingAction::PanelChecklist { .. }
                | PendingAction::PanelSelection { .. }
                | PendingAction::PanelInput { .. }
                | PendingAction::PanelConfirm { .. } => self.panel_prompt_result(action, value)?,
                PendingAction::CreateFile { .. }
                | PendingAction::ViewPath { .. }
                | PendingAction::CreateDirectory { .. }
                | PendingAction::DeletePath { .. }
                | PendingAction::TrashPath { .. }
                | PendingAction::DeleteRemotePath { .. }
                | PendingAction::CleanupPartialRemote { .. }
                | PendingAction::SaveFileAs { .. }
                | PendingAction::SaveContentAs { .. }
                | PendingAction::ConfirmSaveFileAs { .. }
                | PendingAction::ConfirmSaveContentAs { .. }
                | PendingAction::SaveBinary
                | PendingAction::CopyPath { .. }
                | PendingAction::MovePath { .. }
                | PendingAction::PackPaths { .. }
                | PendingAction::UnpackArchives { .. }
                | PendingAction::ConfirmUnpack { .. }
                | PendingAction::UnpackPassword { .. }
                | PendingAction::SelectByMask { .. }
                | PendingAction::ArchivePassword { .. }
                | PendingAction::BatchFileOperation { .. }
                | PendingAction::ContinueBatchOperation { .. }
                | PendingAction::RenameWithPattern { .. }
                | PendingAction::CancelOperation(_)
                | PendingAction::ReplaceInContent { .. }
                | PendingAction::SwitchDirectory
                | PendingAction::GoToPath { .. }
                | PendingAction::CancelCopyCleanup { .. }
                | PendingAction::ChangePermissions { .. }
                | PendingAction::FollowSymlink { .. }
                | PendingAction::ResolveOperationConflict { .. }
                | PendingAction::RenameOperationConflict { .. } => {
                    self.file_result(action, value)?
                }
                PendingAction::HostKey { .. }
                | PendingAction::VfsMessage
                | PendingAction::ConnectionLost { .. } => self.remote_result(action, value)?,
                PendingAction::Vault
                | PendingAction::ClosePanel
                | PendingAction::CloseEditorWithSave
                | PendingAction::StopEditing { .. }
                | PendingAction::CloseEditorExternal
                | PendingAction::CloseEditorConflict
                | PendingAction::OverwriteRemoteSave { .. }
                | PendingAction::ChangeEditorTabSize
                | PendingAction::GotoLine
                | PendingAction::QuitApplication
                | PendingAction::Settings
                | PendingAction::NextPanel
                | PendingAction::PrevPanel
                | PendingAction::LspRenameSymbol { .. }
                | PendingAction::CommandPalette
                | PendingAction::PluginWindow { .. } => self.editor_result(action, value)?,
                PendingAction::SwitchProject
                | PendingAction::CloseProject { .. }
                | PendingAction::TransferProject { .. }
                | PendingAction::ConfirmProjectMove { .. }
                | PendingAction::NewProject
                | PendingAction::DeleteProject { .. }
                | PendingAction::DeleteBookmark { .. }
                | PendingAction::DeleteBookmarkGroup { .. }
                | PendingAction::EditBookmark { .. }
                | PendingAction::RelinkProject { .. }
                | PendingAction::AddBookmark { .. }
                | PendingAction::RenameBookmark { .. } => self.project_result(action, value)?,
                PendingAction::OpenGitStatus
                | PendingAction::OpenGitLog
                | PendingAction::GitFileAction { .. }
                | PendingAction::GitCommit { .. }
                | PendingAction::GitRevertFile { .. }
                | PendingAction::GitRevertAll { .. }
                | PendingAction::GitStashPush { .. }
                | PendingAction::GitStashDrop { .. }
                | PendingAction::GitStashRename { .. }
                | PendingAction::GitStashAction { .. } => self.git_result(action, value)?,
                PendingAction::CreateCommand
                | PendingAction::EditCommand { .. }
                | PendingAction::ChooseDebugLaunch
                | PendingAction::DebugSetup
                | PendingAction::ConfirmProjectCommand { .. }
                | PendingAction::TrustLanguageWorkspace { .. }
                | PendingAction::ApproveProjectCommand { .. }
                | PendingAction::RunCommandWithParams { .. }
                | PendingAction::DeleteCommand { .. }
                | PendingAction::RenameCommand { .. } => self.command_result(action, value)?,
                PendingAction::RelinkSessions { .. }
                | PendingAction::ChangeAgentCwd { .. }
                | PendingAction::AiCreate { .. }
                | PendingAction::AiDelete { .. }
                | PendingAction::AiRename { .. } => self.agent_result(action, value)?,
                PendingAction::DbFilter
                | PendingAction::DbRowEdit { .. }
                | PendingAction::DbConnectionError => self.db_result(action, value)?,
            }
        }
        Ok(())
    }
}

/// The task key of a content-search replace: one runs at a time.
const CONTENT_REPLACE_TASK: &str = "content-replace";

impl App {
    /// Replace `replace_with` in the files selected in the active file
    /// manager's content search, on a worker: thousands of files rewritten
    /// froze the window. The search closes at once, its results about to be
    /// stale; a report says what was done when the worker is. A second
    /// replace while one runs is refused, not queued.
    fn start_content_replace(&mut self, replace_with: &str) {
        let t = termide_i18n::t();
        if self.task_running(CONTENT_REPLACE_TASK) {
            let lines = vec![(String::new(), t.replace_already_running().to_string())];
            let modal = termide_modal::InfoModal::new(t.find_bar_replace(), lines);
            self.state
                .show_message_modal(termide_modal::ActiveModal::Info(Box::new(modal)));
            return;
        }
        let Some(fm) = self.active_file_manager_mut() else {
            return;
        };
        let plan = fm.content_replace_plan(replace_with);
        fm.close_file_search();
        let Some(plan) = plan else {
            return;
        };
        self.spawn_task(
            Some(CONTENT_REPLACE_TASK),
            t.busy_replacing(),
            move || plan.run(),
            |app, outcome| app.report_content_replace(outcome),
        );
    }

    /// What a content-search replace did, in a report that waits behind an
    /// open question.
    fn report_content_replace(&mut self, outcome: termide_panel_file_manager::ReplaceOutcome) {
        let t = termide_i18n::t();
        let mut lines = vec![(
            String::new(),
            t.replace_done_fmt(outcome.occurrences, outcome.files),
        )];
        if let Some((path, error)) = outcome.failed.first() {
            lines.push((
                String::new(),
                t.replace_failed_fmt(outcome.failed.len(), &path.display().to_string(), error),
            ));
        }
        let modal = termide_modal::InfoModal::new(t.replace_done_title(), lines);
        self.state
            .show_message_modal(termide_modal::ActiveModal::Info(Box::new(modal)));
    }
}

/// Whether a modal answer accepts quitting.
///
/// Quit asks behind a `ConfirmModal`, which answers with a `bool`. Any other
/// value means the answer did not come from that confirmation — an
/// `InfoModal` reports `()` — and quitting on it would end the application
/// on a keystroke that only dismissed a message.
fn quit_is_confirmed(value: &termide_modal::ModalOutput) -> bool {
    value.get::<bool>().copied().unwrap_or(false)
}

/// Give a paste to the open modal, if any. An open modal takes the paste
/// even when it has no field to put it in: the panel beneath it is not the
/// one the user is typing in, so the paste must never reach it.
fn paste_into_modal(modal: Option<&mut termide_modal::ActiveModal>, text: &str) -> bool {
    match modal {
        Some(modal) => {
            modal.handle_paste(text);
            true
        }
        None => false,
    }
}

/// Whether `chord` is the key that opened `modal`, which closes it again. The
/// help window sees to its own. A plain character is left to the modal, whose
/// filter it is typed into, and so is a key a settings field is taking.
fn closes_what_it_opened(
    modal: &ActiveModal,
    chord: &termide_core::KeyChord,
    config: &termide_config::Config,
) -> bool {
    use crossterm::event::KeyModifiers;
    let keys = &config.general.keybindings;
    let binding = match modal {
        ActiveModal::CommandPalette(_) => &keys.open_command_palette,
        ActiveModal::Projects(_) => &keys.open_projects,
        ActiveModal::Settings(settings) if !settings.takes_every_key() => &keys.open_preferences,
        _ => return false,
    };
    let key = &chord.canonical;
    let typed = matches!(key.code, KeyCode::Char(_))
        && !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
    !typed
        && binding
            .as_ref()
            .is_some_and(|binding| binding.matches_canonical(key))
}

/// A conflict question closed without an answer (Esc, the close button)
/// stands for Cancel. Left pending, a batch came straight back to the same
/// question, and a copy worker waiting on the answer waited forever.
fn conflict_dismissal_as_cancel(
    modal: &ActiveModal,
    result: ModalResult<termide_modal::ModalOutput>,
) -> ModalResult<termide_modal::ModalOutput> {
    use termide_modal::{ConflictResolution, ModalPayload};
    match result {
        ModalResult::Cancelled if matches!(modal, ActiveModal::Conflict(_)) => {
            ModalResult::Confirmed(ConflictResolution::Cancel.wrap())
        }
        other => other,
    }
}

/// The host-key answer a dialog result stands for: the button pressed, and
/// Cancel for anything else.
fn host_key_answer(
    value: &termide_modal::ModalOutput,
) -> termide_panel_file_manager::HostKeyAnswer {
    use termide_panel_file_manager::HostKeyAnswer;
    match value.get::<termide_modal::InfoActionResult>() {
        Some(termide_modal::InfoActionResult::Action(id)) => HostKeyAnswer::from_action(id),
        _ => HostKeyAnswer::Cancel,
    }
}

/// A dialog closed without an answer: for the host-key question, its key
/// and the answer that stands for (Cancel, as the preselected button);
/// `None` for any other action.
fn dismissed_host_key(
    action: &termide_state::PendingAction,
) -> Option<(&str, &str, termide_panel_file_manager::HostKeyAnswer)> {
    match action {
        termide_state::PendingAction::HostKey { url, fingerprint } => Some((
            url,
            fingerprint,
            termide_panel_file_manager::HostKeyAnswer::Cancel,
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{dismissed_host_key, host_key_answer, paste_into_modal, quit_is_confirmed};
    use termide_modal::{ActiveModal, ConfirmModal, ModalPayload};

    #[test]
    fn the_key_that_opened_a_window_closes_it() {
        use super::closes_what_it_opened;
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use termide_config::KeyBinding;
        let mut config = termide_config::Config::default();
        config.normalize();
        let chord = |c, mods| {
            termide_core::KeyChord::new(
                KeyEvent::new(KeyCode::Char(c), mods),
                &termide_core::KeyNormalizer::default(),
            )
        };
        let palette =
            ActiveModal::CommandPalette(Box::new(termide_modal::CommandPaletteModal::new(vec![])));
        let projects =
            ActiveModal::Projects(Box::new(termide_modal::ProjectsModal::new("", vec![])));
        let ctrl_p = chord('p', KeyModifiers::CONTROL);
        assert!(closes_what_it_opened(&palette, &ctrl_p, &config));
        assert!(!closes_what_it_opened(&projects, &ctrl_p, &config));
        assert!(closes_what_it_opened(
            &projects,
            &chord('\\', KeyModifiers::ALT),
            &config
        ));
        // Bound to a plain letter, the key is typed into the filter.
        config.general.keybindings.open_command_palette = Some(KeyBinding::Single("p".into()));
        let p = chord('p', KeyModifiers::NONE);
        assert!(!closes_what_it_opened(&palette, &p, &config));
    }

    #[test]
    fn an_open_modal_swallows_a_paste_it_has_no_field_for() {
        let mut modal = ActiveModal::Confirm(Box::new(ConfirmModal::new("Delete", "Sure?")));
        assert!(!modal.handle_paste("rm -rf"));
        assert!(paste_into_modal(Some(&mut modal), "rm -rf"));
    }

    #[test]
    fn without_a_modal_a_paste_goes_to_the_panel() {
        assert!(!paste_into_modal(None, "text"));
    }

    /// Esc on the unknown-host-key dialog answers Cancel, as the button
    /// does: the file manager used to keep waiting on the key until its next
    /// connect attempt, and the stale action stayed pending.
    #[test]
    fn a_dismissed_host_key_dialog_answers_cancel() {
        use termide_panel_file_manager::HostKeyAnswer;
        use termide_state::PendingAction;
        let action = PendingAction::HostKey {
            url: "sftp://example.com:2222/".to_string(),
            fingerprint: "SHA256:abc".to_string(),
        };
        let (url, fingerprint, answer) = dismissed_host_key(&action).unwrap();
        assert_eq!(url, "sftp://example.com:2222/");
        assert_eq!(fingerprint, "SHA256:abc");
        assert_eq!(answer, HostKeyAnswer::Cancel);
        assert_eq!(answer, host_key_answer(&().wrap()));

        // Other actions are left alone.
        assert!(dismissed_host_key(&PendingAction::QuitApplication).is_none());
    }

    #[test]
    fn host_key_buttons_give_their_answers() {
        use termide_modal::InfoActionResult;
        use termide_panel_file_manager::HostKeyAnswer;
        let pressed = |id: &str| host_key_answer(&InfoActionResult::Action(id.to_string()).wrap());
        assert_eq!(pressed(HostKeyAnswer::REMEMBER), HostKeyAnswer::Remember);
        assert_eq!(pressed(HostKeyAnswer::ONCE), HostKeyAnswer::Once);
        assert_eq!(pressed(HostKeyAnswer::CANCEL), HostKeyAnswer::Cancel);
    }

    /// Esc on a conflict question answers Cancel; other modals' dismissals
    /// stay dismissals.
    #[test]
    fn a_dismissed_conflict_question_answers_cancel() {
        use super::conflict_dismissal_as_cancel;
        use termide_modal::{ConflictModal, ConflictResolution, ModalResult};
        let conflict = ActiveModal::Conflict(Box::new(ConflictModal::new(
            std::path::Path::new("/src/a.txt"),
            std::path::Path::new("/dst/a.txt"),
            2,
        )));
        match conflict_dismissal_as_cancel(&conflict, ModalResult::Cancelled) {
            ModalResult::Confirmed(value) => {
                assert_eq!(
                    value.get::<ConflictResolution>(),
                    Some(&ConflictResolution::Cancel)
                );
            }
            ModalResult::Cancelled => panic!("Esc must answer the conflict"),
        }
        let confirm = ActiveModal::Confirm(Box::new(ConfirmModal::new("Delete", "Sure?")));
        assert!(matches!(
            conflict_dismissal_as_cancel(&confirm, ModalResult::Cancelled),
            ModalResult::Cancelled
        ));
    }

    #[test]
    fn only_an_accepted_confirmation_quits() {
        assert!(quit_is_confirmed(&true.wrap()));
        assert!(!quit_is_confirmed(&false.wrap()));
    }

    /// The report of a finished command is an `InfoModal`, whose Enter
    /// answers `()`. It must not be read as consent to quit: a quit refused
    /// earlier used to stay pending, and the next modal's Enter ran it.
    #[test]
    fn a_message_modal_answering_nothing_does_not_quit() {
        assert!(!quit_is_confirmed(&().wrap()));
        assert!(!quit_is_confirmed(&String::from("yes").wrap()));
    }
}
