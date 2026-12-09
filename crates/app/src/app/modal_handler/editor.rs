//! The answers about editors, panels and the application itself.

use anyhow::Result;
use termide_state::PendingAction;

use super::super::App;
use super::quit_is_confirmed;
use crate::PanelExt;

impl App {
    /// Act on the answer `value` to `action`, an editor, panel or application prompt.
    pub(super) fn editor_result(
        &mut self,
        action: PendingAction,
        value: termide_modal::ModalOutput,
    ) -> Result<()> {
        match action {
            PendingAction::Vault => {
                self.vault_prompt_confirmed(value);
            }
            PendingAction::ClosePanel => {
                self.handle_close_panel(value)?;
            }
            PendingAction::CloseEditorWithSave => {
                self.handle_close_editor_with_save(value)?;
            }
            PendingAction::StopEditing { path } => {
                if let Some(&choice) = value.get::<usize>() {
                    self.stop_editing(&path, choice);
                }
            }
            PendingAction::CloseEditorExternal => {
                self.handle_close_editor_external(value)?;
            }
            PendingAction::CloseEditorConflict => {
                self.handle_close_editor_conflict(value)?;
            }
            PendingAction::OverwriteRemoteSave {
                editor_path,
                server_mtime,
                close_after,
            } => {
                if value.get::<bool>().copied().unwrap_or(false) {
                    self.overwrite_remote_save(editor_path, server_mtime, close_after);
                }
            }
            PendingAction::ChangeEditorTabSize => {
                if let Some(text) = value.get::<String>() {
                    if let Ok(n) = text.trim().parse::<usize>() {
                        let n = n.clamp(1, 16);
                        if let Some(panel) = self.layout_manager.active_panel_mut() {
                            if let Some(editor) = panel.as_editor_mut() {
                                editor.set_tab_size_override(Some(n));
                            }
                        }
                    }
                }
            }
            PendingAction::GotoLine => {
                if let Some(text) = value.get::<String>() {
                    // Accept "line" or "line:column" (1-based, matching the
                    // status-bar Pos display).
                    let raw = text.trim();
                    let mut parts = raw.splitn(2, ':');
                    if let Some(Ok(line)) = parts.next().map(|s| s.trim().parse::<usize>()) {
                        if line > 0 {
                            let column = parts
                                .next()
                                .and_then(|s| s.trim().parse::<usize>().ok())
                                .filter(|&c| c > 0)
                                .map(|c| c - 1)
                                .unwrap_or(0);
                            self.event_goto_position(line - 1, column);
                        }
                    }
                }
            }
            PendingAction::QuitApplication => {
                // Only an accepted answer quits. Quit always asks behind a
                // ConfirmModal, whose result is a `bool`; every other arm of
                // this match checks that bool and this one did not, so a
                // quit the user refused — or an answer from any other modal
                // — ended the application.
                if quit_is_confirmed(&value) {
                    self.state.quit();
                }
            }
            // Closing the settings carries nothing: they save as they change.
            PendingAction::Settings => {}
            // Navigation actions are handled in key_handler, should not get here
            PendingAction::NextPanel | PendingAction::PrevPanel => {}
            // LSP rename symbol: user confirmed new name in the input modal
            PendingAction::LspRenameSymbol {
                file_path,
                line,
                column,
            } => {
                self.handle_lsp_rename_symbol(file_path, line, column, value)?;
            }
            // Command palette: user chose a command by index
            PendingAction::CommandPalette => {
                self.handle_command_palette_result(value)?;
            }
            PendingAction::PluginWindow { request } => {
                self.answer_plugin_window(request, &value);
            }
            _ => unreachable!("handle_modal_result dispatches only this area here"),
        }
        Ok(())
    }
}
