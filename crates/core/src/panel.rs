//! Panel trait definition for termide panels.
//!
//! The new Panel trait is designed to be decoupled from AppState,
//! using event-driven communication instead.

use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crossterm::event::MouseEvent;
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
};
use termide_config::Config;
use termide_theme::{SyntaxStyles, Theme};

use crate::{CommandResult, KeyChord, PanelCommand, PanelEvent};

// Re-export PanelState from termide-project for unified type
pub use termide_project::{AgentSetupState, PanelState};

/// Configuration settings relevant to panels.
///
/// Subset of the full application config that panels need for rendering.
#[derive(Debug, Clone)]
pub struct PanelConfig {
    /// Tab size for editor
    pub tab_size: usize,
    /// Enable word wrapping
    pub word_wrap: bool,
    /// Show line numbers in editor
    pub show_line_numbers: bool,
    /// Show hidden files in file manager
    pub show_hidden_files: bool,
}

impl Default for PanelConfig {
    fn default() -> Self {
        Self {
            tab_size: 4,
            word_wrap: false,
            show_line_numbers: true,
            show_hidden_files: false,
        }
    }
}

/// Render context passed to panels during rendering.
///
/// Contains all information a panel needs for rendering
/// without requiring access to the full application state.
pub struct RenderContext<'a> {
    /// Current theme colors
    pub theme: &'a ThemeColors,
    /// Panel configuration
    pub config: &'a PanelConfig,
    /// Whether this panel is currently focused
    pub is_focused: bool,
    /// Panel index in container (for displaying [X] button)
    pub panel_index: usize,
    /// Terminal width
    pub terminal_width: u16,
    /// Terminal height
    pub terminal_height: u16,
    /// X position of the left border, for marks drawn on it.
    pub border_left_x: Option<u16>,
    /// X position of right border (for scrollbar rendering on border)
    pub border_right_x: Option<u16>,
    /// Y position of the bottom border (for a horizontal scrollbar drawn on the
    /// frame). `None` when the panel has no bottom border (e.g. side-by-side
    /// layouts that omit it).
    pub border_bottom_y: Option<u16>,
}

/// Minimal theme colors needed for rendering.
///
/// This is a subset of the full Theme, containing only
/// the colors needed for panel rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeColors {
    pub fg: Color,
    pub bg: Color,
    pub selection_bg: Color,
    pub selection_fg: Color,
    pub border: Color,
    pub border_focused: Color,
    pub line_numbers: Color,
    pub cursor: Color,
    pub status_bar_bg: Color,
    pub status_bar_fg: Color,
    // Semantic colors
    pub disabled: Color,
    pub success: Color,
    pub warning: Color,
    pub error: Color,
    pub info: Color,
    /// The theme's own colors of code.
    pub syntax: SyntaxStyles,
}

impl Default for ThemeColors {
    fn default() -> Self {
        Self {
            fg: Color::White,
            bg: Color::Black,
            selection_bg: Color::Blue,
            selection_fg: Color::White,
            border: Color::DarkGray,
            border_focused: Color::Cyan,
            line_numbers: Color::DarkGray,
            cursor: Color::Yellow,
            status_bar_bg: Color::DarkGray,
            status_bar_fg: Color::White,
            disabled: Color::DarkGray,
            success: Color::Green,
            warning: Color::Yellow,
            error: Color::Red,
            info: Color::Cyan,
            syntax: SyntaxStyles::EMPTY,
        }
    }
}

/// The color that stands for field `index` of [`ThemeColors::SLOTS`]. No
/// theme draws with these: lines rendered with the slot palette carry them
/// until [`ThemeColors::resolve_slot`] puts in the real colors.
const fn theme_slot(index: u8) -> Color {
    Color::Rgb(0x01, 0x02, index)
}

impl ThemeColors {
    /// A palette of stand-ins, one per field. Text laid out with it does not
    /// depend on the theme, so a change of theme only resolves the colors on
    /// output rather than laying the text out again.
    pub const SLOTS: Self = Self {
        fg: theme_slot(0),
        bg: theme_slot(1),
        selection_bg: theme_slot(2),
        selection_fg: theme_slot(3),
        border: theme_slot(4),
        border_focused: theme_slot(5),
        line_numbers: theme_slot(6),
        cursor: theme_slot(7),
        status_bar_bg: theme_slot(8),
        status_bar_fg: theme_slot(9),
        disabled: theme_slot(10),
        success: theme_slot(11),
        warning: theme_slot(12),
        error: theme_slot(13),
        info: theme_slot(14),
        syntax: SyntaxStyles::EMPTY,
    };

    /// This palette's color for `color` when it is one of [`Self::SLOTS`].
    #[must_use]
    pub fn resolve_slot(&self, color: Color) -> Option<Color> {
        let Color::Rgb(0x01, 0x02, index) = color else {
            return None;
        };
        Some(match index {
            0 => self.fg,
            1 => self.bg,
            2 => self.selection_bg,
            3 => self.selection_fg,
            4 => self.border,
            5 => self.border_focused,
            6 => self.line_numbers,
            7 => self.cursor,
            8 => self.status_bar_bg,
            9 => self.status_bar_fg,
            10 => self.disabled,
            11 => self.success,
            12 => self.warning,
            13 => self.error,
            14 => self.info,
            _ => return None,
        })
    }
}

impl From<&Theme> for ThemeColors {
    fn from(theme: &Theme) -> Self {
        Self {
            fg: theme.fg,
            bg: theme.bg,
            selection_bg: theme.selected_bg,
            selection_fg: theme.selected_fg,
            border: theme.disabled,
            border_focused: theme.accented_fg,
            line_numbers: theme.disabled,
            cursor: theme.accented_fg,
            status_bar_bg: theme.accented_bg,
            status_bar_fg: theme.fg,
            disabled: theme.disabled,
            success: theme.success,
            warning: theme.warning,
            error: theme.error,
            info: theme.accented_fg, // Use accented_fg as info color
            syntax: theme.syntax,
        }
    }
}

impl ThemeColors {
    /// Determine if this is a light theme based on background luminance.
    /// Uses ITU-R BT.601 relative luminance formula.
    pub fn is_light_theme(&self) -> bool {
        match self.bg {
            Color::Rgb(r, g, b) => {
                let luminance = 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32;
                luminance > 128.0
            }
            Color::White | Color::Gray => true,
            _ => false,
        }
    }
}

/// Unified search interface for panels that support text search.
///
/// Implemented by Editor (text search) and Terminal (scrollback search).
/// This trait allows the modal handler to dispatch search actions
/// without knowing the concrete panel type.
pub trait Searchable {
    /// Start a new search with the given query. `use_regex` treats the query
    /// as a regular expression (panels that don't support regex may ignore it
    /// and match literally).
    fn start_search(&mut self, query: String, case_sensitive: bool, use_regex: bool);
    /// Navigate to the next match.
    fn search_next(&mut self);
    /// Navigate to the previous match.
    fn search_prev(&mut self);
    /// Close search and clear highlights.
    fn close_search(&mut self);
    /// Get current match info: (current_index, total_matches).
    fn get_search_match_info(&self) -> Option<(usize, usize)>;
}

/// What a panel offers a custom command's placeholders (`{file}`, `{files}`,
/// `{line}`, `{col}`): local paths only, lines and columns 1-based.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandContext {
    /// The file the panel is on: an editor's file, the entry under a file
    /// manager's cursor.
    pub file: Option<PathBuf>,
    /// The files the panel has selected; the file alone when nothing is.
    pub files: Vec<PathBuf>,
    pub line: Option<usize>,
    pub col: Option<usize>,
}

/// Panel width preference for auto-stacking into existing groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidthPreference {
    /// Prefer the narrowest existing group (sidebar-like panels).
    PreferNarrow,
    /// Prefer the widest existing group (content panels).
    PreferWide,
    /// No preference — use current (focused) group.
    NoPreference,
}

/// Which end of a panel title the header drops when the title does not fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TitleCut {
    /// Drop the beginning and keep the end, as for a path whose last
    /// component matters most.
    #[default]
    Start,
    /// Drop the end and keep the beginning, as for a label followed by text
    /// that reads from the left.
    End,
}

/// How a panel wants its height inside a stacked column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeightMode {
    /// Share the column with the other panels: the height comes from the
    /// user's resizes (or an equal split) and is kept in the project layout.
    Free,
    /// Take exactly this many rows, borders included, and leave the rest of
    /// the column to the free panels. The layout asks again on every frame,
    /// so the value may follow the content. The column caps it so the free
    /// panels keep room, and a manual resize of the panel switches it to
    /// `Free` until it is closed.
    FitContent(u16),
}

/// Visual role of a status-bar segment; mapped to theme colours by the renderer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentKind {
    /// Dim label / separator text (field names like `View:`, ` │ `).
    Label,
    /// Informational value: normal colour, regular weight (e.g. `LF`, `UTF-8`).
    Value,
    /// Clickable / changeable value: normal colour, bold to signal it.
    Active,
    /// Inactive option of a toggle.
    Inactive,
    /// Good-news emphasis (e.g. a count of selected items).
    Success,
    /// Warning emphasis.
    Warn,
    /// Error emphasis.
    Error,
    /// Flexible gap (its text is ignored): pushes the segments after it to
    /// the right edge. When the bar is too narrow, the segments before it are
    /// cut instead of the ones after it.
    Spacer,
}

/// A status-bar segment contributed by a panel via [`Panel::status_segments`].
///
/// The global status bar renders the focused panel's segments left-to-right;
/// a [`StatusSegment::spacer`] right-aligns the ones after it.
/// A segment with `action = Some(id)` is a clickable chip: a click is routed
/// back to the panel through [`Panel::handle_status_action`].
#[derive(Debug, Clone)]
pub struct StatusSegment {
    /// Text to display (the panel includes its own spacing/separators).
    pub text: String,
    /// Visual role.
    pub kind: SegmentKind,
    /// `Some(id)` makes the segment a clickable chip routed to the panel.
    pub action: Option<&'static str>,
}

impl StatusSegment {
    /// Non-interactive segment.
    pub fn new(text: impl Into<String>, kind: SegmentKind) -> Self {
        Self {
            text: text.into(),
            kind,
            action: None,
        }
    }

    /// Flexible gap that right-aligns the segments after it.
    pub fn spacer() -> Self {
        Self::new("", SegmentKind::Spacer)
    }

    /// Clickable chip whose click is routed to the panel's
    /// [`Panel::handle_status_action`] with `action`.
    pub fn clickable(text: impl Into<String>, kind: SegmentKind, action: &'static str) -> Self {
        Self {
            text: text.into(),
            kind,
            action: Some(action),
        }
    }

    /// The ` │ ` between two fields.
    pub fn separator() -> Self {
        Self::new(" │ ", SegmentKind::Label)
    }

    /// A field's dim name and its value: `Line: 12`. The label comes
    /// translated, its colon included.
    pub fn labelled(label: &str, value: impl Into<String>) -> Vec<Self> {
        vec![
            Self::new(format!("{label} "), SegmentKind::Label),
            Self::new(value, SegmentKind::Value),
        ]
    }

    /// A status line of `fields`, the most telling first: a narrow bar cuts
    /// its end. Empty fields are left out.
    pub fn line(fields: impl IntoIterator<Item = Vec<Self>>) -> Vec<Self> {
        let mut line = Vec::new();
        for field in fields {
            if field.iter().all(|segment| segment.text.is_empty()) {
                continue;
            }
            line.push(if line.is_empty() {
                Self::new(" ", SegmentKind::Label)
            } else {
                Self::separator()
            });
            line.extend(field);
        }
        line
    }

    /// The fields a read-only viewer's status line starts with, in the
    /// editor's order: ` View: <mode> │ Edit: no │ `. The labels come
    /// translated: `view` and `edit` the field names, `no` the value. The
    /// `Edit` field is a chip that sends [`EDIT_SOURCE_ACTION`], which
    /// [`edit_source_event`] answers.
    pub fn viewer_fields(view: &str, mode: &str, edit: &str, no: &str) -> Vec<Self> {
        vec![
            Self::new(" ", SegmentKind::Label),
            Self::new(format!("{view} "), SegmentKind::Label),
            Self::new(mode, SegmentKind::Value),
            Self::separator(),
            Self::clickable(format!("{edit} "), SegmentKind::Label, EDIT_SOURCE_ACTION),
            Self::clickable(no, SegmentKind::Active, EDIT_SOURCE_ACTION),
            Self::separator(),
        ]
    }
}

/// The status action of a read-only viewer's `Edit: no` chip (see
/// [`StatusSegment::viewer_fields`]).
pub const EDIT_SOURCE_ACTION: &str = "edit_source";

/// What a viewer of `path` answers a status `action` with when it is
/// [`EDIT_SOURCE_ACTION`]: swap the viewer in place for the editable source.
pub fn edit_source_event(action: &str, path: &Path) -> Option<Vec<PanelEvent>> {
    (action == EDIT_SOURCE_ACTION).then(|| vec![PanelEvent::SwapActiveToText(path.to_path_buf())])
}

/// Trait for all termide panels.
///
/// Panels communicate with the application through `PanelEvent`s
/// instead of directly modifying application state.
pub trait Panel: Any {
    /// Unique name for panel identification.
    fn name(&self) -> &'static str;

    /// Dynamic title for display in the panel header.
    fn title(&self) -> String;

    /// Optional per-instance header icon, overriding the by-name default
    /// (e.g. a globe for a viewer showing a fetched web page). `None` uses the
    /// panel-type icon.
    fn icon(&self) -> Option<&str> {
        None
    }

    /// Prepare panel for rendering (update cached theme/config).
    ///
    /// Called before render() to sync panel's internal state with current app
    /// state. `config` is borrowed so the per-frame call is a no-op for panels
    /// that ignore it and at most one `Arc::clone` for panels that cache it.
    fn prepare_render(&mut self, theme: &Theme, config: &Arc<Config>) {
        let _ = (theme, config);
    }

    /// Render the panel to the buffer.
    ///
    /// # Arguments
    /// * `area` - The area to render into
    /// * `buf` - The buffer to render to
    /// * `ctx` - Render context with theme and focus info
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext);

    /// Handle a keyboard input event.
    ///
    /// `chord` carries both the raw `KeyEvent` from crossterm and the
    /// canonical form for hotkey matching. Use `chord.canonical` when
    /// comparing against bindings (`HotkeyTable::matches_canonical`,
    /// vim command interpretation); use `chord.raw` for text input
    /// (`InsertChar`), PTY passthrough (`modern_key_bytes`), and
    /// search-buffer typing.
    ///
    /// Returns a list of events to be processed by the application.
    fn handle_key(&mut self, chord: KeyChord) -> Vec<PanelEvent>;

    /// Handle mouse input.
    ///
    /// # Arguments
    /// * `event` - The mouse event
    /// * `panel_area` - The panel's area (for coordinate translation)
    fn handle_mouse(&mut self, event: MouseEvent, panel_area: Rect) -> Vec<PanelEvent> {
        let _ = (event, panel_area);
        vec![]
    }

    /// Handle coalesced scroll events.
    ///
    /// Called when multiple scroll events are batched together.
    /// This is more efficient than processing individual scroll events.
    ///
    /// Optional — panels that don't need custom scroll handling can rely on
    /// the default empty implementation.
    ///
    /// # Arguments
    /// * `delta` - Combined scroll delta (positive=down, negative=up)
    /// * `panel_area` - The panel's area
    fn handle_scroll(&mut self, delta: i32, panel_area: Rect) -> Vec<PanelEvent> {
        let _ = (delta, panel_area);
        vec![]
    }

    /// Handle coalesced wheel scrolling together with the event it began
    /// with: where the pointer is and the modifiers held (Shift+wheel).
    ///
    /// This is what the application calls; the default ignores the event
    /// and forwards to [`Panel::handle_scroll`].
    fn handle_wheel(&mut self, event: MouseEvent, delta: i32, panel_area: Rect) -> Vec<PanelEvent> {
        let _ = event;
        self.handle_scroll(delta, panel_area)
    }

    /// Periodic tick for background tasks.
    ///
    /// Called periodically to allow panels to perform background work
    /// and emit events.
    fn tick(&mut self) -> Vec<PanelEvent> {
        vec![]
    }

    /// Handle a command from the application.
    ///
    /// Commands allow the App to interact with panels without downcasting.
    /// Each panel type implements only the commands it supports.
    ///
    /// # Arguments
    /// * `cmd` - The command to handle
    ///
    /// # Returns
    /// A result indicating the outcome of the command.
    fn handle_command(&mut self, cmd: PanelCommand<'_>) -> CommandResult {
        let _ = cmd;
        CommandResult::None
    }

    /// Segments this panel contributes to the global status bar.
    ///
    /// Rendered left-to-right when this panel is focused; an empty list (the
    /// default) leaves the status bar to its other content. A segment with
    /// `action = Some(id)` is a clickable chip whose click is routed back via
    /// [`Panel::handle_status_action`].
    fn status_segments(&self) -> Vec<StatusSegment> {
        vec![]
    }

    /// Handle a click on a clickable status-bar segment (by its `action` id).
    ///
    /// Returns events to be processed by the application.
    fn handle_status_action(&mut self, action: &str) -> Vec<PanelEvent> {
        let _ = action;
        vec![]
    }

    /// Extra entries this panel contributes to its `[≡]` action menu, as
    /// `(label, action_id)` pairs appended above the generic move/close items.
    /// An empty list (the default) adds nothing. A chosen entry is routed back
    /// via [`Panel::handle_status_action`] using its `action_id`.
    fn context_menu_items(&self) -> Vec<(String, String)> {
        vec![]
    }

    /// Check if panel should automatically close.
    ///
    /// Returns true if panel should be closed
    /// (e.g., terminal after process completion).
    fn should_auto_close(&self) -> bool {
        false
    }

    /// Check if panel needs confirmation before closing.
    ///
    /// Returns Some(message) if confirmation is needed (e.g., unsaved changes).
    fn needs_close_confirmation(&self) -> Option<String> {
        None
    }

    /// Check if panel captures Escape key.
    ///
    /// Returns true if panel handles Escape internally
    /// (e.g., when search mode is active).
    fn captures_escape(&self) -> bool {
        false
    }

    /// Close transient popups (selector dropdowns and the like).
    ///
    /// Called before every render of a panel that is not focused, so an open
    /// dropdown closes whichever way the panel lost focus. Must be cheap and
    /// idempotent.
    fn close_popups(&mut self) {}

    /// Whether the click that focuses this panel also acts inside it.
    ///
    /// When false, a left press on the panel while it is not the active one
    /// only activates it: the press, its drag and its release never reach
    /// [`Panel::handle_mouse`], so the user clicks again where they meant to.
    fn focus_click_acts(&self) -> bool {
        true
    }

    /// Serialize panel state for the project layout.
    ///
    /// Returns None if panel should not be saved in the layout.
    /// The project_dir is provided for saving unsaved buffers.
    fn to_state(&self, project_dir: &Path) -> Option<PanelState> {
        let _ = project_dir;
        None
    }

    // === Additional methods for application integration ===

    /// Get current working directory (for file manager and terminals).
    fn get_working_directory(&self) -> Option<PathBuf> {
        None
    }

    /// The file, selection and cursor a custom command run from this panel
    /// may refer to; empty for a panel with none.
    fn command_context(&self) -> CommandContext {
        CommandContext::default()
    }

    /// Get working directory as display string (includes URL for remote paths).
    /// Override this for panels that support remote paths.
    fn get_working_directory_display(&self) -> Option<String> {
        self.get_working_directory()
            .map(|p| p.display().to_string())
    }

    /// Check if there are running child processes (for terminal).
    fn has_running_processes(&self) -> bool {
        false
    }

    /// Terminate all child processes (for terminal).
    fn kill_processes(&mut self) {}

    /// Width preference for auto-stacking into existing groups.
    fn width_preference(&self) -> WidthPreference {
        WidthPreference::NoPreference
    }

    /// How the panel wants its height inside a stacked column. Queried on
    /// every layout pass, so it must be cheap.
    fn height_mode(&self) -> HeightMode {
        HeightMode::Free
    }

    /// Work the user started in the panel that still runs (a stage, a
    /// branch switch): what to call it and when it started, for the status
    /// bar's busy indicator. Queried on every tick, so it must be cheap.
    fn busy(&self) -> Option<(&str, std::time::Instant)> {
        None
    }

    /// Whether the panel waits for the user (a question to answer, finished
    /// work to look at). The header of an unfocused panel is highlighted while
    /// this holds; the panel clears it once it renders focused.
    fn needs_attention(&self) -> bool {
        false
    }

    /// Which end of the title the header drops when the panel is too narrow
    /// for it. The spinner prefix and the `(status)` suffix survive either way.
    fn title_cut(&self) -> TitleCut {
        TitleCut::Start
    }

    /// Colorize the truncated title for the panel header.
    ///
    /// Override this to apply per-segment coloring (e.g. git indicators).
    /// Default implementation returns the title in a single style.
    fn colorize_title(&self, truncated: &str, base_style: Style) -> Line<'static> {
        Line::from(Span::styled(truncated.to_string(), base_style))
    }
}

/// Reaching the concrete panel behind a `dyn Panel`, through the trait's
/// `Any` supertrait.
macro_rules! panel_downcasts {
    ($($dyn:ty),*) => {$(
        impl $dyn {
            /// This panel as `Any`.
            pub fn as_any(&self) -> &dyn Any {
                self
            }

            /// This panel as mutable `Any`.
            pub fn as_any_mut(&mut self) -> &mut dyn Any {
                self
            }

            /// The panel as a `T`, if it is one.
            pub fn downcast_ref<T: Panel>(&self) -> Option<&T> {
                self.as_any().downcast_ref()
            }

            /// The panel as a mutable `T`, if it is one.
            pub fn downcast_mut<T: Panel>(&mut self) -> Option<&mut T> {
                self.as_any_mut().downcast_mut()
            }

            /// Whether the panel is a `T`.
            pub fn is<T: Panel>(&self) -> bool {
                self.as_any().is::<T>()
            }
        }
    )*};
}

panel_downcasts!(dyn Panel, dyn Panel + Send);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewer_fields_read_like_the_editor_and_edit_swaps_to_the_source() {
        let segs = StatusSegment::viewer_fields("View:", "rendered", "Edit:", "no");
        let text: String = segs.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text, " View: rendered │ Edit: no │ ");
        let chips: Vec<_> = segs.iter().filter_map(|s| s.action).collect();
        assert_eq!(chips, [EDIT_SOURCE_ACTION, EDIT_SOURCE_ACTION]);

        let path = Path::new("/x/a.md");
        assert!(matches!(
            edit_source_event(EDIT_SOURCE_ACTION, path).as_deref(),
            Some([PanelEvent::SwapActiveToText(p)]) if p == path
        ));
        assert!(edit_source_event("other", path).is_none());
    }
}
