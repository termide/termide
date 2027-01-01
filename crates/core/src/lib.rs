//! Core types and traits for termide panels.
//!
//! This crate provides the foundational abstractions for building panels
//! in termide without coupling them to the application state.

static VERSION: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// Full version string for display: the crate version plus the git commit it
/// was built from, e.g. `"0.23.1 (50b81b1a)"`. The binary stamps it in its
/// own build script and hands it over with [`set_version`] at startup, so a
/// new commit rebuilds the binary alone rather than every crate depending on
/// this one. Until then, and in tests, just the crate version.
pub fn version() -> &'static str {
    VERSION.get().copied().unwrap_or(env!("CARGO_PKG_VERSION"))
}

/// Record the full version string; only the first call counts.
pub fn set_version(version: &'static str) {
    let _ = VERSION.set(version);
}

pub mod command;
pub mod credentials;
pub mod event;
pub mod frame_writer;
pub mod graphics_cells;
pub mod hotkey_table;
pub mod key_chord;
pub mod links;
pub mod model_label;
pub mod operation_id;
pub mod panel;
pub mod scrollbar;
pub mod seen_arc;
pub mod terminal_caps;
pub mod terminal_modes;
pub mod terminal_probe;
pub mod util;
pub mod wide_cells;

pub use command::{CommandResult, PanelCommand};
pub use credentials::{CredentialAttempt, SecretText};
pub use event::{
    AgentSnippet, ChecklistButton, ChecklistGroup, ChecklistItem, ChecklistOutcome,
    ChecklistRefresh, ChecklistSwitch, ConfirmAction, ConflictResolution, DelegateRestart, Event,
    EventHandler, GitOperationType, InputAction, PanelEvent, ReferenceLocation, SelectAction,
    SnippetSource, SnippetWanted, TerminalPart, VimPanelDirection,
};
pub use frame_writer::{FrameWriter, HeldFrame};
pub use graphics_cells::{pin_graphics_anchor_width, GraphicsCells};
pub use hotkey_table::HotkeyTable;
pub use key_chord::KeyChord;
pub use links::LinkTarget;
pub use operation_id::OperationId;
pub use panel::{
    edit_source_event, AgentSetupState, CommandContext, HeightMode, Panel, PanelConfig, PanelState,
    RenderContext, Searchable, SegmentKind, StatusSegment, ThemeColors, TitleCut, WidthPreference,
    EDIT_SOURCE_ACTION,
};
pub use scrollbar::{ScrollAxis, ScrollBarGeometry, ScrollBars};
pub use seen_arc::SeenArc;
pub use terminal_caps::{
    attention_mark, get_terminal_caps, init_terminal_caps, refresh_terminal_caps, set_icon_mode,
    use_emoji_icons, ColorDepth, TerminalCaps,
};
pub use terminal_modes::{
    adopt_variation_selector_width, enter_terminal_modes, leave_terminal_modes,
    probe_variation_selector_width, variation_selector_width_override, VS16_WIDTH_ENV,
};
pub use terminal_probe::{probe_terminal, TerminalProbe};
pub use wide_cells::mark_variation_selector_tails;
// Re-export keyboard primitives so panels can stay on `termide_core` as
// their dependency surface.
pub use termide_keyboard::{running_over_ssh, KeyNormalizer, KeyboardCaps};

// Re-export theme and config for convenience
pub use termide_config::Config;
pub use termide_theme::Theme;
