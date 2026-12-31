//! Input-related state for the editor.

use std::ops::Range;

use crate::click_tracker::ClickTracker;

/// Input-related state for the editor.
#[derive(Default)]
pub(crate) struct InputState {
    /// Mouse click tracking for double-click detection.
    pub click_tracker: ClickTracker,
    /// Preferred column for vertical navigation (maintains column across lines),
    /// in screen columns from the start of the visual row.
    pub preferred_column: Option<usize>,
    /// Where the last vertical move left the cursor (line, column). The
    /// preferred column holds only while the cursor is still there.
    pub preferred_column_cursor: Option<(usize, usize)>,
    /// Left mouse button is currently held down during selection.
    pub selection_drag_active: bool,
    /// Last known mouse position (column, row) in screen coordinates.
    pub last_mouse_position: Option<(u16, u16)>,
    /// Content area bounds for auto-scroll checks: (x, y, width, height).
    pub content_bounds: Option<(u16, u16, u16, u16)>,
    /// The address under the pointer while `Ctrl` is held, drawn as a link:
    /// its line and the graphemes it spans.
    pub hovered_link: Option<(usize, Range<usize>)>,
}

impl InputState {
    /// Create new InputState.
    pub fn new() -> Self {
        Self::default()
    }
}
