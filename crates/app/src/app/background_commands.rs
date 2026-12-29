//! The custom commands running in the background. Each runs in a terminal of
//! its own, held here while no panel shows it: the operations panel opens
//! it, closing that panel hands it back. A command that succeeds is let go
//! as it ends; one that fails stays until its card is dismissed.

use termide_core::Panel;
use termide_file_ops::OperationId;
use termide_layout::LayoutManager;
use termide_panel_terminal::{CommandExit, Terminal};

use super::App;
use crate::state::kill_process_tree;

/// A terminal's size until a panel shows it.
const ROWS: u16 = 40;
const COLS: u16 = 160;

/// A background command, from its start until its card goes.
pub struct BackgroundCommand {
    id: OperationId,
    /// Its terminal, while no panel shows it.
    terminal: Option<Terminal>,
    exit: CommandExit,
    pid: Option<u32>,
}

impl std::fmt::Debug for BackgroundCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BackgroundCommand")
            .field("id", &self.id)
            .field("pid", &self.pid)
            .finish_non_exhaustive()
    }
}

fn shows(panel: &dyn Panel, id: OperationId) -> bool {
    panel
        .downcast_ref::<Terminal>()
        .is_some_and(|terminal| terminal.background_command() == Some(id.0))
}

/// Give `terminal`, taken out of a panel, back to its command; one whose
/// command is gone comes back, to be dropped.
fn hand_back(commands: &mut [BackgroundCommand], terminal: Terminal) -> Option<Terminal> {
    let Some(command) = commands
        .iter_mut()
        .find(|command| terminal.background_command() == Some(command.id.0))
    else {
        return Some(terminal);
    };
    command.terminal = Some(terminal);
    None
}

/// Take the terminals of background commands out of `layout`, whose panels
/// are about to go, and give them back to their commands.
pub(super) fn reclaim(commands: &mut [BackgroundCommand], layout: &mut LayoutManager, width: u16) {
    let shown = layout.remove_panels_where(
        |panel| {
            panel
                .downcast_ref::<Terminal>()
                .is_some_and(|terminal| terminal.background_command().is_some())
        },
        width,
    );
    for panel in shown {
        let panel: Box<dyn std::any::Any> = panel;
        if let Ok(terminal) = panel.downcast::<Terminal>() {
            drop(hand_back(commands, *terminal));
        }
    }
}

impl App {
    /// Start `line` in `cwd` as a background command labelled `label`, with
    /// a card in the operations panel.
    pub(in crate::app) fn start_background_command(
        &mut self,
        label: &str,
        line: &str,
        cwd: &std::path::Path,
        env: &[(String, Option<String>)],
    ) -> anyhow::Result<()> {
        let id = self.state.next_synthetic_operation_id();
        let terminal = Terminal::new_background_command(ROWS, COLS, id.0, line, cwd, env, label)?;
        self.state.track_operation(
            id,
            crate::state::TrackedOperation {
                op_type: termide_state::OperationType::CommandBackground,
                source: label.to_string(),
                dest: String::new(),
                total_files: 0,
                total_bytes: 0,
            },
        );
        self.state.background_commands.push(BackgroundCommand {
            id,
            exit: terminal.command_exit(),
            pid: terminal.child_pid(),
            terminal: Some(terminal),
        });
        self.open_operations_panel()
    }

    /// Show the output of background command `id` in a panel: the one that
    /// shows it already is focused, one left in another project comes here.
    pub(in crate::app) fn show_operation_output(&mut self, id: OperationId) {
        self.state.needs_redraw = true;
        if self
            .layout_manager
            .focus_panel_where(|panel| shows(panel, id))
        {
            return;
        }
        let width = self.state.terminal.width;
        let hidden = self
            .state
            .background_commands
            .iter_mut()
            .find(|command| command.id == id)
            .and_then(|command| command.terminal.take())
            .map(|terminal| Box::new(terminal) as Box<dyn Panel>);
        let panel = hidden.or_else(|| {
            self.open_projects.parked_mut().find_map(|(_, parked)| {
                parked
                    .layout
                    .remove_panels_where(|panel| shows(panel, id), width)
                    .pop()
            })
        });
        if let Some(panel) = panel {
            self.add_panel(panel);
        }
    }

    /// Close the active panel when it shows a background command: the
    /// command keeps its terminal, and runs on. Whether it did.
    pub(in crate::app) fn collapse_background_command(&mut self) -> bool {
        let shown = self.layout_manager.active_panel().is_some_and(|panel| {
            panel
                .downcast_ref::<Terminal>()
                .is_some_and(|terminal| terminal.background_command().is_some())
        });
        let Some(position) = self
            .layout_manager
            .active_panel_position()
            .filter(|_| shown)
        else {
            return false;
        };
        let width = self.state.terminal.width;
        let Some(panel) = self.layout_manager.remove_panel_at(position, width) else {
            return false;
        };
        let panel: Box<dyn std::any::Any> = panel;
        if let Ok(terminal) = panel.downcast::<Terminal>() {
            drop(hand_back(&mut self.state.background_commands, *terminal));
        }
        self.state.needs_redraw = true;
        true
    }

    /// Settle the background commands that have ended.
    pub(super) fn check_bg_command_completion(&mut self) {
        let mut failed = false;
        let state = &mut self.state;
        let operations = &mut state.active_operations;
        let mut changed = false;
        state.background_commands.retain(|command| {
            let Some(op) = operations.get_mut(&command.id) else {
                return false;
            };
            if op.ended.is_some() {
                return true;
            }
            let Some(exit_code) = command.exit.code() else {
                return true;
            };
            changed = true;
            if exit_code == 0 {
                operations.remove(&command.id);
                return false;
            }
            op.ended = Some(termide_state::CommandEnd {
                exit_code,
                ran: op.started_at.elapsed(),
            });
            failed = true;
            true
        });
        if changed {
            state.operations_panel_dirty = true;
            state.needs_redraw = true;
        }
        // A failure is told by its card, so there is a panel to show it.
        let has_panel = self
            .layout_manager
            .iter_all_panels()
            .any(|panel| panel.name() == "operations");
        if failed && !has_panel {
            let _ = self.open_operations_panel();
        }
    }

    /// Take the card of background command `id` off the operations panel,
    /// ending the command if it still runs. A panel showing its output
    /// stays, to be read.
    pub(in crate::app) fn drop_background_command(&mut self, id: OperationId) {
        let commands = &mut self.state.background_commands;
        if let Some(position) = commands.iter().position(|command| command.id == id) {
            let command = commands.remove(position);
            // A pid already collected may be another program's by now.
            if let (Some(pid), None) = (command.pid, command.exit.code()) {
                kill_process_tree(pid);
            }
        }
        self.state.untrack_operation(id);
        self.state.needs_redraw = true;
    }

    /// The labels of the background commands still running, oldest first.
    pub(super) fn running_background_commands(&self) -> Vec<String> {
        self.state
            .background_commands
            .iter()
            .filter(|command| command.exit.code().is_none())
            .filter_map(|command| self.state.active_operations.get(&command.id))
            .map(|op| op.source.clone())
            .collect()
    }
}
