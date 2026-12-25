//! Application orchestrator for termide.
//!
//! This crate ties the panels, modals, and layout together and provides:
//! - `App` struct — the main application and event loop
//! - `AppState` — global application state
//!
//! The concrete orchestration logic lives in the `app` module; shared
//! contracts (`StateManager`, `ModalManager`, `PanelProvider`, …) come from
//! the `app-core` crate, re-exported below.

// Internal modules
pub mod app;
pub mod layout_store;
pub mod open_projects;
pub mod panel_ext;
pub mod projects_menu;
mod remote_stats;
pub mod state;
mod state_operations;
mod state_types;
pub mod termination;

// Re-export main types for convenience
pub use app::agent_panel::{run_agent_headless, run_recall, web_browser_shown, HeadlessOutput};
pub use app::App;
pub use layout_store::LayoutPersistence;
pub use panel_ext::PanelExt;
pub use state::AppState;
pub use termide_panel_terminal::wait_for_closing_terminals;

// Note: anyhow::Result is available through re-exports if needed

// Re-export the app-core crate and its commonly used types.
pub use termide_app_core;
pub use termide_app_core::{
    AppCommand, Direction, LayoutController, Message, ModalManager, PanelProvider, PanelType,
    StateManager,
};

/// The event loop ended by a panic. The panic hook has given the terminal
/// back and printed the panic, and the unsaved changes are kept for the next
/// start.
#[derive(Debug)]
pub struct Panicked(pub String);

impl std::fmt::Display for Panicked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "internal error ({}); unsaved changes are kept for the next start",
            self.0
        )
    }
}

impl std::error::Error for Panicked {}
