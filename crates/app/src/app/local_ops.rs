//! Batch operation scheduling, between the items of a batch and between
//! batches.

use super::App;

impl App {
    /// Go on with the running batch, or start the next one waiting, once
    /// nothing is in flight.
    pub(super) fn check_pending_batch_operation(&mut self) {
        // Don't start new operation if OperationManager already has active operations
        if self.state.has_pending_operations() {
            return;
        }
        // The batch waits for the server to say where its item goes.
        if self.destination_resolves.holds_batch() {
            return;
        }
        if let Some(operation) = self.state.batch.running.take() {
            self.process_batch_operation(operation);
        } else if !self.state.batch_is_busy() {
            if let Some(operation) = self.state.batch.waiting.pop_front() {
                self.process_batch_operation(operation);
            }
        }
    }
}
