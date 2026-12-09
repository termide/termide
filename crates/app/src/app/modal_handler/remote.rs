//! The answers about remote connections: host keys and lost connections.

use anyhow::Result;
use termide_state::PendingAction;

use super::super::App;
use super::host_key_answer;

impl App {
    /// Act on the answer `value` to `action`, a host key or lost connection prompt.
    pub(super) fn remote_result(
        &mut self,
        action: PendingAction,
        value: termide_modal::ModalOutput,
    ) -> Result<()> {
        match action {
            PendingAction::HostKey { url, fingerprint } => {
                self.answer_host_key(&url, &fingerprint, host_key_answer(&value));
            }
            // VFS message / connection-error recovery dialog. Plain "OK"
            // modals return id "ok" (ignored); the dead-session dialog
            // returns reconnect / go_local / close.
            PendingAction::VfsMessage => {}
            PendingAction::ConnectionLost { ticket } => {
                self.handle_connection_lost_answer(ticket, value);
            }
            _ => unreachable!("handle_modal_result dispatches only this area here"),
        }
        Ok(())
    }
}
