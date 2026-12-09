//! The answers about commands, debug launches and project trust.

use anyhow::Result;
use termide_state::PendingAction;

use super::super::App;

impl App {
    /// Act on the answer `value` to `action`, a command, debug launch or project trust prompt.
    pub(super) fn command_result(
        &mut self,
        action: PendingAction,
        value: termide_modal::ModalOutput,
    ) -> Result<()> {
        match action {
            PendingAction::CreateCommand => {
                use termide_modal::CommandConfigResult;
                if let Some(result) = value.get::<CommandConfigResult>() {
                    self.handle_command_config_result(result)?;
                }
                self.state.cache.commands_registry = None;
                self.state.cache.hotkey_table = None;
            }
            PendingAction::EditCommand {
                command_name,
                is_project,
                ..
            } => {
                use termide_modal::CommandConfigResult;
                if let Some(result) = value.get::<CommandConfigResult>() {
                    self.handle_edit_command_config_result(command_name, is_project, result)?;
                }
            }
            PendingAction::ChooseDebugLaunch => {
                self.handle_debug_choice(value)?;
            }
            PendingAction::DebugSetup => {
                use termide_modal::CommandParamsResult;
                if let Some(result) = value.get::<CommandParamsResult>() {
                    self.handle_debug_setup(&result.values)?;
                }
            }
            PendingAction::ConfirmProjectCommand { command } => {
                if value.get::<bool>().copied().unwrap_or(false) {
                    // The command as it was shown, not as the file may
                    // read by now.
                    self.approve_shown_command(&command);
                    self.start_command(command)?;
                }
            }
            PendingAction::TrustLanguageWorkspace { lang, root } => {
                if value.get::<bool>().copied().unwrap_or(false) {
                    self.trust_language_workspace(&lang, &root);
                }
            }
            PendingAction::ApproveProjectCommand { command } => {
                if value.get::<bool>().copied().unwrap_or(false) {
                    self.approve_shown_command(&command);
                }
            }
            PendingAction::RunCommandWithParams { command } => {
                use termide_modal::CommandParamsResult;
                if let Some(result) = value.get::<CommandParamsResult>() {
                    self.run_command_with_params(&command, &result.values)?;
                }
            }
            PendingAction::DeleteCommand {
                command_name,
                is_project,
                ..
            } => {
                if value.get::<bool>().copied().unwrap_or(false) {
                    let config_dir = if is_project {
                        self.project_root.join(".termide")
                    } else {
                        termide_config::get_config_dir()
                            .unwrap_or_else(|_| std::path::PathBuf::from("."))
                    };
                    let mut metadata =
                        termide_config::commands::CommandsMetadata::load(&config_dir);
                    metadata.entries.remove(&command_name);
                    if let Err(e) = metadata.save(&config_dir) {
                        self.state.set_error(
                            termide_i18n::t()
                                .settings_save_failed_fmt(&format!("commands.toml: {e}")),
                        );
                    }
                    self.state.cache.commands_registry = None;
                    self.state.cache.hotkey_table = None;
                    self.state.needs_redraw = true;
                }
            }
            PendingAction::RenameCommand {
                command_name,
                is_project,
                group,
                selected,
            } => {
                let mut taken = None;
                if let Some(new_name) = value.get::<String>() {
                    let sanitized = termide_modal::sanitize_filename(new_name.trim());
                    if !sanitized.is_empty() && sanitized != command_name {
                        let config_dir = if is_project {
                            self.project_root.join(".termide")
                        } else {
                            termide_config::get_config_dir()
                                .unwrap_or_else(|_| std::path::PathBuf::from("."))
                        };
                        let mut metadata =
                            termide_config::commands::CommandsMetadata::load(&config_dir);
                        if metadata.entries.contains_key(&sanitized) {
                            // Renaming onto another command would replace it.
                            taken = Some(sanitized);
                        } else if let Some(entry) = metadata.entries.remove(&command_name) {
                            metadata.entries.insert(sanitized, entry);
                            if let Err(e) = metadata.save(&config_dir) {
                                self.state.set_error(
                                    termide_i18n::t()
                                        .settings_save_failed_fmt(&format!("commands.toml: {e}")),
                                );
                            }
                        }
                        self.state.cache.commands_registry = None;
                        self.state.cache.hotkey_table = None;
                    }
                }
                match taken {
                    Some(name) => {
                        self.show_error_modal(termide_i18n::t().command_name_taken_fmt(&name))
                    }
                    None => self.reopen_commands_menu(group, selected),
                }
            }
            _ => unreachable!("handle_modal_result dispatches only this area here"),
        }
        Ok(())
    }
}
