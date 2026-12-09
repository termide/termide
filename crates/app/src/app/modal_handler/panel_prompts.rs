//! The answers to the prompts a panel raised: they go back to the panel that asked.

use anyhow::Result;
use termide_state::PendingAction;

use super::super::App;

impl App {
    /// Act on the answer `value` to `action`, a prompt a panel raised.
    pub(super) fn panel_prompt_result(
        &mut self,
        action: PendingAction,
        value: termide_modal::ModalOutput,
    ) -> Result<()> {
        match action {
            PendingAction::PanelChecklist { action } => {
                // Like a selection, to the focused panel that raised it;
                // cancelling changes nothing.
                if let Some(outcome) = value.get::<termide_core::ChecklistOutcome>() {
                    if let Some(panel) = self.asking_panel_mut() {
                        panel.handle_command(termide_core::PanelCommand::ChecklistDone {
                            action,
                            checked: outcome.checked.clone(),
                        });
                    }
                    self.state.needs_redraw = true;
                }
            }
            PendingAction::PanelSelection { action } => {
                // Cancelling leaves the panel unanswered on purpose: it
                // keeps its pending state and can re-ask. Deliver to the
                // focused panel — the one that raised the prompt — not the
                // first that happens to handle it, so with several panels of
                // the same kind open the answer lands where it was asked.
                // A list answers with the rows picked, a row of
                // buttons (`ShowChoice`) with the one pressed.
                if let Some(index) = value
                    .get::<Vec<usize>>()
                    .and_then(|picked| picked.first().copied())
                    .or_else(|| value.get::<usize>().copied())
                {
                    if let Some(panel) = self.asking_panel_mut() {
                        panel.handle_command(termide_core::PanelCommand::SelectionMade {
                            action,
                            index,
                        });
                    }
                    self.state.needs_redraw = true;
                }
            }
            PendingAction::PanelInput { action } => {
                // The typed answer goes to the focused panel that raised the
                // prompt (e.g. renaming a session), not the first panel that
                // recognises the action — otherwise, with several agent
                // panels open, the wrong session would be renamed.
                if let Some(text) = value.get::<String>() {
                    if let Some(panel) = self.asking_panel_mut() {
                        panel.handle_command(termide_core::PanelCommand::InputSubmitted {
                            action,
                            text: text.clone(),
                        });
                    }
                    self.state.needs_redraw = true;
                }
            }
            PendingAction::PanelConfirm { action } => {
                // Only an accepted confirmation reaches the panel; on cancel
                // it stays as it was. As with the input and selection
                // prompts, deliver to the focused panel that raised it.
                if value.get::<bool>().copied().unwrap_or(false) {
                    if let Some(panel) = self.asking_panel_mut() {
                        panel.handle_command(termide_core::PanelCommand::Confirmed { action });
                    }
                    self.state.needs_redraw = true;
                }
            }
            _ => unreachable!("handle_modal_result dispatches only this area here"),
        }
        Ok(())
    }
}
