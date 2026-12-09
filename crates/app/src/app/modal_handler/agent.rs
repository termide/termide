//! The answers about agent sessions and AI definitions.

use anyhow::Result;
use termide_state::PendingAction;

use super::super::App;

impl App {
    /// Act on the answer `value` to `action`, an agent session or AI definition prompt.
    pub(super) fn agent_result(
        &mut self,
        action: PendingAction,
        value: termide_modal::ModalOutput,
    ) -> Result<()> {
        match action {
            PendingAction::RelinkSessions { dir, cwd } => {
                match value.get::<std::path::PathBuf>().cloned() {
                    Some(target) => self.relink_sessions(dir, cwd, target)?,
                    None => self.reopen_ai_menu(termide_state::AiSection::Sessions),
                }
            }
            PendingAction::ChangeAgentCwd { session, cwd } => {
                self.handle_change_agent_cwd(value, session.as_deref(), &cwd)?;
            }
            PendingAction::AiCreate {
                section,
                scope_global,
            } => {
                if let Some(name) = value.get::<String>() {
                    self.ai_create_item(section, scope_global, name)?;
                }
            }
            PendingAction::AiDelete { section, path } => {
                if value.get::<bool>().copied().unwrap_or(false) {
                    self.ai_delete_item(section, &path)?;
                    self.reopen_ai_menu(section);
                }
            }
            PendingAction::AiRename { section, path } => {
                if let Some(new_name) = value.get::<String>() {
                    self.ai_rename_item(section, &path, new_name)?;
                }
                self.reopen_ai_menu(section);
            }
            _ => unreachable!("handle_modal_result dispatches only this area here"),
        }
        Ok(())
    }
}
