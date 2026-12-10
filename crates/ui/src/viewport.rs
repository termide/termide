//! Viewport management for scrollable lists.
//!
//! Provides reusable scroll offset and cursor visibility logic
//! for panels that display scrollable lists of items.

/// Adjust a scroll `offset` so item `selected` is visible within a window of
/// `height` rows, returning the new offset.
///
/// This is the free-function form of [`Viewport::ensure_visible`] for the many
/// list panels and modals that track a bare `(offset, selected, height)` triple
/// rather than a [`Viewport`]. It performs only the bring-into-view step (no
/// upper clamp against a total count); callers that need one apply it
/// separately. A `height` of 0 leaves the offset unchanged.
#[must_use]
pub fn ensure_offset_visible(offset: usize, selected: usize, height: usize) -> usize {
    if height == 0 {
        return offset;
    }
    if selected < offset {
        selected
    } else if selected >= offset + height {
        selected + 1 - height
    } else {
        offset
    }
}

/// Mouse-wheel step for a list with a selection: scroll the window by `rows`
/// (negative is up) and pull `selected` into it, returning the new
/// `(offset, selected)`.
///
/// Moving the selection instead and letting [`ensure_offset_visible`] drag the
/// window along leaves the view still until the selection reaches its edge,
/// which reads as lag — and as nothing at all when the selection is not drawn
/// because the list is unfocused. `len` is the item count and `height` the
/// rows on screen; a `height` of 0 is treated as 1.
#[must_use]
pub fn wheel_scroll(
    offset: usize,
    selected: usize,
    len: usize,
    height: usize,
    rows: isize,
) -> (usize, usize) {
    if len == 0 {
        return (0, 0);
    }
    let height = height.max(1);
    let max_offset = len.saturating_sub(height);
    let offset = offset.saturating_add_signed(rows).min(max_offset);
    let last = len - 1;
    let selected = selected.clamp(offset.min(last), (offset + height - 1).min(last));
    (offset, selected)
}

/// Selection and scroll window of a one-row-per-item list.
///
/// Gathers the moves list panels and modals used to hand-roll: step and
/// page the selection, keep it in view, scroll by the wheel or a dragged
/// thumb. The list itself and the window height stay with the caller, which
/// passes them in: heights differ by header rows and borders, and a list may
/// change length between calls. Moves only touch `selected`; call
/// [`ListCursor::ensure_visible`] afterwards to bring the window along.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ListCursor {
    /// Index of the selected item.
    pub selected: usize,
    /// Index of the first item in the window.
    pub offset: usize,
}

impl ListCursor {
    /// Select the first item with the window at the top.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Select the previous item, stopping at the first; whether it moved.
    pub fn prev(&mut self) -> bool {
        if self.selected > 0 {
            self.selected -= 1;
            true
        } else {
            false
        }
    }

    /// Select the next of `len` items, stopping at the last; whether it moved.
    pub fn next(&mut self, len: usize) -> bool {
        if self.selected + 1 < len {
            self.selected += 1;
            true
        } else {
            false
        }
    }

    /// Select the next of `len` items, from the last back to the first;
    /// whether it moved. An empty list leaves it alone.
    pub fn next_wrapping(&mut self, len: usize) -> bool {
        if len == 0 {
            return false;
        }
        let old = self.selected;
        self.selected = (self.selected + 1) % len;
        self.selected != old
    }

    /// Select the previous of `len` items, from the first round to the
    /// last; whether it moved. An empty list leaves it alone.
    pub fn prev_wrapping(&mut self, len: usize) -> bool {
        if len == 0 {
            return false;
        }
        let old = self.selected;
        self.selected = if self.selected == 0 {
            len - 1
        } else {
            self.selected - 1
        };
        self.selected != old
    }

    /// Move the selection by `delta` items, clamped to the last of `len`.
    /// An empty list leaves it alone.
    pub fn move_by(&mut self, delta: isize, len: usize) {
        if len > 0 {
            self.selected = self.selected.saturating_add_signed(delta).min(len - 1);
        }
    }

    /// Move the selection `page` items up, stopping at the first.
    pub fn page_up(&mut self, page: usize) {
        self.selected = self.selected.saturating_sub(page);
    }

    /// Move the selection `page` items down, stopping at the last of `len`.
    pub fn page_down(&mut self, page: usize, len: usize) {
        self.selected = (self.selected + page).min(len.saturating_sub(1));
    }

    /// Scroll the window of `height` rows just enough to show the selection;
    /// see [`ensure_offset_visible`].
    pub fn ensure_visible(&mut self, height: usize) {
        self.offset = ensure_offset_visible(self.offset, self.selected, height);
    }

    /// Keep a window of `height` rows from running past the end of `len`
    /// items.
    pub fn clamp_offset(&mut self, len: usize, height: usize) {
        self.offset = self.offset.min(len.saturating_sub(height));
    }

    /// Mouse wheel: scroll the window by `rows` and pull the selection into
    /// it; see [`wheel_scroll`].
    pub fn wheel(&mut self, rows: isize, len: usize, height: usize) {
        (self.offset, self.selected) = wheel_scroll(self.offset, self.selected, len, height, rows);
    }

    /// Put the window at `offset` (a dragged scrollbar thumb) and pull the
    /// selection into its `visible` rows, as the wheel does, so the two stay
    /// consistent. The offset is taken as given; `visible` of 0 counts as 1.
    pub fn set_offset(&mut self, offset: usize, len: usize, visible: usize) {
        self.offset = offset;
        let visible = visible.max(1);
        let last = len.saturating_sub(1);
        let low = offset.min(last);
        let high = (offset + visible - 1).min(last);
        self.selected = self.selected.clamp(low, high);
    }
}

/// Viewport state for scrollable content.
///
/// Handles scroll offset calculation to ensure the cursor/selected item
/// remains visible within the viewport.
#[derive(Debug, Clone, Default)]
pub struct Viewport {
    /// Current scroll offset (first visible item index).
    pub offset: usize,
    /// Number of visible items in the viewport.
    pub visible_height: usize,
    /// Total number of items (for bounds checking).
    pub total_items: usize,
}

impl Viewport {
    /// Create a new viewport with given dimensions.
    pub fn new(visible_height: usize, total_items: usize) -> Self {
        Self {
            offset: 0,
            visible_height,
            total_items,
        }
    }

    /// Update visible height (e.g., on resize).
    pub fn set_visible_height(&mut self, height: usize) {
        self.visible_height = height;
        self.clamp_offset();
    }

    /// Update total items count.
    pub fn set_total_items(&mut self, total: usize) {
        self.total_items = total;
        self.clamp_offset();
    }

    /// Ensure scroll offset is within valid bounds.
    pub fn clamp_offset(&mut self) {
        if self.total_items == 0 || self.visible_height == 0 {
            self.offset = 0;
            return;
        }
        let max_offset = self.total_items.saturating_sub(self.visible_height);
        if self.offset > max_offset {
            self.offset = max_offset;
        }
    }

    /// Ensure the given cursor position is visible.
    ///
    /// Adjusts scroll offset if necessary to bring cursor into view.
    /// Returns true if offset was changed.
    pub fn ensure_visible(&mut self, cursor: usize) -> bool {
        if self.visible_height == 0 {
            return false;
        }

        let old_offset = self.offset;

        // Cursor is above visible area
        if cursor < self.offset {
            self.offset = cursor;
        }
        // Cursor is below visible area
        else if cursor >= self.offset + self.visible_height {
            self.offset = cursor.saturating_sub(self.visible_height) + 1;
        }

        self.clamp_offset();
        self.offset != old_offset
    }

    /// Scroll up by one item. Returns true if scroll occurred.
    pub fn scroll_up(&mut self) -> bool {
        if self.offset > 0 {
            self.offset -= 1;
            true
        } else {
            false
        }
    }

    /// Scroll down by one item. Returns true if scroll occurred.
    pub fn scroll_down(&mut self) -> bool {
        let max_offset = self.total_items.saturating_sub(self.visible_height);
        if self.offset < max_offset {
            self.offset += 1;
            true
        } else {
            false
        }
    }

    /// Scroll up by a page (visible_height items).
    pub fn page_up(&mut self) -> bool {
        if self.offset > 0 {
            self.offset = self.offset.saturating_sub(self.visible_height);
            true
        } else {
            false
        }
    }

    /// Scroll down by a page (visible_height items).
    pub fn page_down(&mut self) -> bool {
        let max_offset = self.total_items.saturating_sub(self.visible_height);
        if self.offset < max_offset {
            self.offset = (self.offset + self.visible_height).min(max_offset);
            true
        } else {
            false
        }
    }

    /// Scroll to top.
    pub fn scroll_to_top(&mut self) -> bool {
        if self.offset > 0 {
            self.offset = 0;
            true
        } else {
            false
        }
    }

    /// Scroll to bottom.
    pub fn scroll_to_bottom(&mut self) -> bool {
        let max_offset = self.total_items.saturating_sub(self.visible_height);
        if self.offset < max_offset {
            self.offset = max_offset;
            true
        } else {
            false
        }
    }

    /// Check if a given item index is visible.
    pub fn is_visible(&self, index: usize) -> bool {
        index >= self.offset && index < self.offset + self.visible_height
    }

    /// Get the range of visible items.
    pub fn visible_range(&self) -> std::ops::Range<usize> {
        self.offset..(self.offset + self.visible_height).min(self.total_items)
    }

    /// Get maximum scroll offset.
    pub fn max_offset(&self) -> usize {
        self.total_items.saturating_sub(self.visible_height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wheel_moves_the_window_at_once() {
        // Selection at the top: one notch shifts the view, not just the row.
        assert_eq!(wheel_scroll(0, 0, 100, 10, 3), (3, 3));
        // Selection mid-window stays put while it remains visible.
        assert_eq!(wheel_scroll(0, 5, 100, 10, 3), (3, 5));
        // Scrolling up pulls it back in from below.
        assert_eq!(wheel_scroll(10, 19, 100, 10, -3), (7, 16));
    }

    #[test]
    fn the_wheel_stops_at_the_ends() {
        assert_eq!(wheel_scroll(88, 95, 100, 10, 3), (90, 95));
        assert_eq!(wheel_scroll(1, 4, 100, 10, -3), (0, 4));
        // A list that fits does not scroll.
        assert_eq!(wheel_scroll(0, 2, 5, 10, 3), (0, 2));
        assert_eq!(wheel_scroll(0, 0, 0, 10, 3), (0, 0));
    }

    fn at(selected: usize, offset: usize) -> ListCursor {
        ListCursor { selected, offset }
    }

    #[test]
    fn list_cursor_steps_stop_at_the_ends() {
        let mut c = at(0, 0);
        assert!(!c.prev());
        assert!(c.next(3));
        assert!(c.next(3));
        assert!(!c.next(3));
        assert_eq!(c.selected, 2);
        assert!(c.prev());
        assert_eq!(c.selected, 1);
        // An empty list never moves.
        let mut empty = at(0, 0);
        assert!(!empty.next(0));
        assert_eq!(empty.selected, 0);
    }

    #[test]
    fn list_cursor_wrapping_steps_go_round() {
        let mut c = at(0, 0);
        assert!(c.prev_wrapping(3));
        assert_eq!(c.selected, 2);
        assert!(c.next_wrapping(3));
        assert_eq!(c.selected, 0);
        assert!(c.next_wrapping(3));
        assert_eq!(c.selected, 1);
        assert!(c.prev_wrapping(3));
        assert_eq!(c.selected, 0);
        // One item: nowhere to go.
        assert!(!c.next_wrapping(1));
        assert!(!c.prev_wrapping(1));
        assert_eq!(c.selected, 0);
        // An empty list leaves the selection alone.
        let mut empty = at(2, 0);
        assert!(!empty.next_wrapping(0));
        assert!(!empty.prev_wrapping(0));
        assert_eq!(empty.selected, 2);
    }

    #[test]
    fn list_cursor_move_by_clamps_to_the_list() {
        let mut c = at(3, 0);
        c.move_by(10, 5);
        assert_eq!(c.selected, 4);
        c.move_by(-10, 5);
        assert_eq!(c.selected, 0);
        // A selection past the end is pulled back even by a step down.
        let mut stale = at(9, 0);
        stale.move_by(1, 5);
        assert_eq!(stale.selected, 4);
        // An empty list leaves the selection alone.
        let mut empty = at(2, 0);
        empty.move_by(1, 0);
        assert_eq!(empty.selected, 2);
    }

    #[test]
    fn list_cursor_pages_stop_at_the_ends() {
        let mut c = at(5, 0);
        c.page_up(10);
        assert_eq!(c.selected, 0);
        c.page_down(10, 25);
        assert_eq!(c.selected, 10);
        c.page_down(10, 25);
        c.page_down(10, 25);
        assert_eq!(c.selected, 24);
        let mut empty = at(0, 0);
        empty.page_down(10, 0);
        assert_eq!(empty.selected, 0);
    }

    #[test]
    fn list_cursor_window_follows_the_selection() {
        let mut c = at(15, 0);
        c.ensure_visible(10);
        assert_eq!(c.offset, 6);
        c.selected = 2;
        c.ensure_visible(10);
        assert_eq!(c.offset, 2);
        // Zero height leaves the window alone.
        c.selected = 40;
        c.ensure_visible(0);
        assert_eq!(c.offset, 2);
    }

    #[test]
    fn list_cursor_clamps_the_window_to_the_list() {
        let mut c = at(0, 20);
        c.clamp_offset(25, 10);
        assert_eq!(c.offset, 15);
        c.clamp_offset(5, 10);
        assert_eq!(c.offset, 0);
    }

    #[test]
    fn list_cursor_wheel_matches_wheel_scroll() {
        let mut c = at(0, 0);
        c.wheel(3, 100, 10);
        assert_eq!(c, at(3, 3));
        let mut c = at(19, 10);
        c.wheel(-3, 100, 10);
        assert_eq!(c, at(16, 7));
    }

    #[test]
    fn list_cursor_set_offset_pulls_the_selection_in() {
        let mut c = at(0, 0);
        c.set_offset(30, 100, 10);
        assert_eq!(c, at(30, 30));
        c.selected = 45;
        c.set_offset(10, 100, 10);
        assert_eq!(c, at(19, 10));
        // Selection inside the window stays.
        c.set_offset(15, 100, 10);
        assert_eq!(c, at(19, 15));
        // Zero visible rows count as one; an empty list selects 0.
        c.set_offset(5, 100, 0);
        assert_eq!(c.selected, 5);
        c.set_offset(3, 0, 10);
        assert_eq!(c, at(0, 3));
    }

    #[test]
    fn test_new() {
        let vp = Viewport::new(10, 100);
        assert_eq!(vp.offset, 0);
        assert_eq!(vp.visible_height, 10);
        assert_eq!(vp.total_items, 100);
    }

    #[test]
    fn test_ensure_visible_cursor_above() {
        let mut vp = Viewport::new(10, 100);
        vp.offset = 20;
        assert!(vp.ensure_visible(15));
        assert_eq!(vp.offset, 15);
    }

    #[test]
    fn test_ensure_visible_cursor_below() {
        let mut vp = Viewport::new(10, 100);
        vp.offset = 0;
        assert!(vp.ensure_visible(15));
        assert_eq!(vp.offset, 6); // 15 - 10 + 1
    }

    #[test]
    fn test_ensure_visible_already_visible() {
        let mut vp = Viewport::new(10, 100);
        vp.offset = 10;
        assert!(!vp.ensure_visible(15)); // 15 is in [10, 20)
        assert_eq!(vp.offset, 10);
    }

    #[test]
    fn test_clamp_offset() {
        let mut vp = Viewport::new(10, 15);
        vp.offset = 20;
        vp.clamp_offset();
        assert_eq!(vp.offset, 5); // max is 15 - 10 = 5
    }

    #[test]
    fn test_scroll_down() {
        let mut vp = Viewport::new(10, 100);
        assert!(vp.scroll_down());
        assert_eq!(vp.offset, 1);
    }

    #[test]
    fn test_scroll_up() {
        let mut vp = Viewport::new(10, 100);
        vp.offset = 5;
        assert!(vp.scroll_up());
        assert_eq!(vp.offset, 4);
    }

    #[test]
    fn test_page_down() {
        let mut vp = Viewport::new(10, 100);
        assert!(vp.page_down());
        assert_eq!(vp.offset, 10);
    }

    #[test]
    fn test_page_up() {
        let mut vp = Viewport::new(10, 100);
        vp.offset = 25;
        assert!(vp.page_up());
        assert_eq!(vp.offset, 15);
    }

    #[test]
    fn test_visible_range() {
        let mut vp = Viewport::new(10, 100);
        vp.offset = 20;
        assert_eq!(vp.visible_range(), 20..30);
    }

    #[test]
    fn test_visible_range_at_end() {
        let mut vp = Viewport::new(10, 25);
        vp.offset = 20;
        assert_eq!(vp.visible_range(), 20..25);
    }

    #[test]
    fn test_ensure_offset_visible_free_fn() {
        // Above the window: snap to the selected row.
        assert_eq!(ensure_offset_visible(20, 15, 10), 15);
        // Below the window: bring the selected row to the last visible slot.
        assert_eq!(ensure_offset_visible(0, 15, 10), 6); // 15 + 1 - 10
                                                         // Already visible: unchanged.
        assert_eq!(ensure_offset_visible(10, 15, 10), 10);
        // Zero height: never touch the offset (and never underflow).
        assert_eq!(ensure_offset_visible(3, 0, 0), 3);
    }

    #[test]
    fn test_is_visible() {
        let mut vp = Viewport::new(10, 100);
        vp.offset = 20;
        assert!(!vp.is_visible(19));
        assert!(vp.is_visible(20));
        assert!(vp.is_visible(29));
        assert!(!vp.is_visible(30));
    }
}
