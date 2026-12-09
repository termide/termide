//! The answers to database panel prompts.

use anyhow::Result;
use termide_state::PendingAction;

use super::super::App;

impl App {
    /// Act on the answer `value` to `action`, a database panel prompt.
    pub(super) fn db_result(
        &mut self,
        action: PendingAction,
        value: termide_modal::ModalOutput,
    ) -> Result<()> {
        match action {
            PendingAction::DbFilter => {
                use termide_modal::DbFilterResult;
                if let Some(result) = value.get::<DbFilterResult>() {
                    if let Some(panel) = self.layout_manager.active_panel_mut() {
                        if let Some(db) = panel.downcast_mut::<termide_panel_db::DbPanel>() {
                            db.apply_filter_result(result.clone());
                        }
                    }
                }
            }
            PendingAction::DbRowEdit {
                row,
                tsv,
                json,
                insert,
            } => {
                use termide_modal::DbRowEditResult;
                if let Some(result) = value.get::<DbRowEditResult>() {
                    // A copy button reports itself instead of changes; the
                    // formats travelled with the action so no call back into
                    // the panel is needed.
                    if let Some(id) = result.copy.as_deref() {
                        let text = match id {
                            "json" => Some(json),
                            "insert" => Some(insert),
                            "tsv" => Some(tsv),
                            _ => None,
                        };
                        if let Some(text) = text {
                            if let Err(e) = termide_clipboard::copy(&text) {
                                log::error!("Failed to copy to clipboard: {}", e);
                            } else {
                                self.state
                                    .set_info(termide_i18n::t().db_copied().to_string());
                            }
                        }
                    } else if let Some(panel) = self.layout_manager.active_panel_mut() {
                        if let Some(db) = panel.downcast_mut::<termide_panel_db::DbPanel>() {
                            db.apply_row_edit(row, result.clone());
                        }
                    }
                }
            }
            PendingAction::DbConnectionError => {
                use termide_modal::InfoActionResult;
                if let Some(InfoActionResult::Action(id)) = value.get::<InfoActionResult>() {
                    match id.as_str() {
                        "reconnect" => {
                            if let Some(panel) = self.layout_manager.active_panel_mut() {
                                if let Some(db) = panel.downcast_mut::<termide_panel_db::DbPanel>()
                                {
                                    db.reconnect();
                                }
                            }
                        }
                        "close" => self.close_panel_at_index(),
                        _ => {}
                    }
                }
            }
            _ => unreachable!("handle_modal_result dispatches only this area here"),
        }
        Ok(())
    }
}
