//! Frame fix-up for terminal graphics an overlay was drawn over.
//!
//! Graphics protocols, as `ratatui-image` emits them, put the escape
//! sequence of an image (Sixel, iTerm2) or of one image row (Kitty unicode
//! placeholders) into a single anchor cell and flag the rest of the image
//! `skip`, so the frame diff never writes them. When a modal or dropdown
//! covers part of the image, the diff writes the overlay's cells there. Once
//! it closes those cells are `skip` again and nothing is sent for them, and
//! an anchor the overlay did not cover is unchanged, so it is not sent
//! either: the overlay stays on screen over the image.
//!
//! While any graphics cell is overdrawn, the anchors that survived are
//! flagged `skip` too. The terminal still shows them, but the frame that
//! follows the overlay has plain anchors that differ from these, so the diff
//! sends them again and the image repaints over the leftovers.

use ratatui::buffer::{Buffer, Cell, CellDiffOption};

/// Graphics cells of a frame, captured after the panels are drawn and before
/// any overlay.
#[derive(Debug, Default)]
pub struct GraphicsCells {
    /// Cells holding an image escape sequence.
    anchors: Vec<usize>,
    /// Cells an image covers without drawing (`skip`).
    covered: Vec<usize>,
}

/// Whether the frame diff leaves `cell` alone. `ratatui-image` still marks
/// the cells an image covers with the deprecated `skip` field, which the
/// diff honours beside `CellDiffOption::Skip`.
fn is_skipped(cell: &Cell) -> bool {
    #[expect(
        deprecated,
        reason = "ratatui-image 10 marks covered cells with Cell::skip"
    )]
    let legacy = cell.skip;
    legacy || matches!(cell.diff_option, CellDiffOption::Skip)
}

/// A graphics escape sequence is the only thing that puts ESC into a cell.
fn is_anchor(cell: &Cell) -> bool {
    cell.symbol().starts_with('\x1b')
}

/// Kitty image data (`ESC _ G`, optionally inside a tmux passthrough) is
/// sent only once, in the first frame after the image is encoded; holding
/// that anchor back would lose the image for good.
fn is_kitty_transmit(symbol: &str) -> bool {
    symbol.starts_with("\x1b_G")
        || symbol
            .strip_prefix("\x1bPtmux;\x1b\x1b")
            .is_some_and(|rest| rest.starts_with("_G"))
}

/// Make every graphics anchor in `buf` one column wide to the frame diff.
///
/// An anchor holds a whole image row of Kitty placeholders, or a whole
/// Sixel or iTerm2 image, and in its first frame the Kitty image data too.
/// The diff takes a cell's width from its symbol, which makes the anchor
/// dozens or thousands of columns wide, and it jumps over that many cells
/// after it: the anchors of the rows below are never sent, though the diff
/// counts them as sent. The terminal keeps whatever the image drew there
/// before, rows of an earlier zoom left on screen. One column is what the
/// anchor takes, the rest of its image being `skip` cells. Call after a
/// frame is rendered and before it is flushed; an anchor already marked
/// `skip` keeps its mark.
pub fn pin_graphics_anchor_width(buf: &mut Buffer) {
    for cell in &mut buf.content {
        if is_anchor(cell) && matches!(cell.diff_option, CellDiffOption::None) {
            cell.set_diff_option(CellDiffOption::ForcedWidth(std::num::NonZeroU16::MIN));
        }
    }
}

impl GraphicsCells {
    /// Record where graphics sit in `buf`. Empty when the frame has none.
    pub fn capture(buf: &Buffer) -> Self {
        let mut cells = Self::default();
        for (i, cell) in buf.content.iter().enumerate() {
            if is_anchor(cell) {
                cells.anchors.push(i);
            } else if is_skipped(cell) {
                cells.covered.push(i);
            }
        }
        if cells.anchors.is_empty() {
            cells.covered.clear();
        }
        cells
    }

    /// Call on the same frame once the overlays are drawn: if any of them
    /// landed on the captured graphics, hold back the surviving anchors so
    /// the next frame without the overlay repaints the images.
    pub fn hold_overdrawn_anchors(&self, buf: &mut Buffer) {
        let cells = &mut buf.content;
        let overdrawn = self.anchors.iter().any(|&i| !is_anchor(&cells[i]))
            || self.covered.iter().any(|&i| !is_skipped(&cells[i]));
        if !overdrawn {
            return;
        }
        for &i in &self.anchors {
            let cell = &mut cells[i];
            if is_anchor(cell) && !is_kitty_transmit(cell.symbol()) {
                cell.set_diff_option(CellDiffOption::Skip);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Rect;
    use ratatui::style::Style;

    const AREA: Rect = Rect {
        x: 0,
        y: 0,
        width: 8,
        height: 4,
    };

    /// Covers a cell as `ratatui-image` does.
    fn mark_covered(cell: &mut Cell) {
        #[expect(
            deprecated,
            reason = "ratatui-image 10 marks covered cells with Cell::skip"
        )]
        cell.set_skip(true);
    }

    /// Panels: an image in rows 1..3, columns 2..6, one anchor per row like
    /// Kitty placeholders, the rest of the image skipped.
    fn panels(anchor: &str) -> Buffer {
        let mut buf = Buffer::filled(AREA, Cell::new("."));
        for y in 1..3 {
            buf[(2, y)].set_symbol(anchor);
            for x in 3..6 {
                mark_covered(&mut buf[(x, y)]);
            }
        }
        buf
    }

    /// A modal over the right part of the image, clear like the real ones.
    fn draw_overlay(buf: &mut Buffer) {
        for y in 1..3 {
            for x in 4..8 {
                buf[(x, y)].reset();
            }
            buf.set_string(4, y, "MMMM", Style::default());
        }
    }

    fn updated(prev: &Buffer, next: &Buffer) -> Vec<(u16, u16)> {
        prev.diff(next)
            .into_iter()
            .map(|(x, y, _)| (x, y))
            .collect()
    }

    #[test]
    fn closing_an_overlay_resends_the_anchors_it_did_not_cover() {
        let image = panels("\x1b[simg");

        let mut with_overlay = panels("\x1b[simg");
        let cells = GraphicsCells::capture(&with_overlay);
        draw_overlay(&mut with_overlay);
        cells.hold_overdrawn_anchors(&mut with_overlay);
        assert!(is_skipped(&with_overlay[(2, 1)]) && is_skipped(&with_overlay[(2, 2)]));
        assert!(updated(&image, &with_overlay).iter().all(|&(x, _)| x >= 4));

        let mut after = panels("\x1b[simg");
        GraphicsCells::capture(&after).hold_overdrawn_anchors(&mut after);
        let resent = updated(&with_overlay, &after);
        assert!(resent.contains(&(2, 1)) && resent.contains(&(2, 2)));
    }

    /// Two image rows, each anchor longer than its row: without the pin,
    /// the diff jumps from the first anchor over the second.
    #[test]
    fn every_anchor_of_a_moved_image_is_sent() {
        let area = Rect::new(0, 0, 8, 3);
        let previous = Buffer::filled(area, Cell::new("."));
        let mut next = Buffer::filled(area, Cell::new("."));
        let row = format!("\x1b[s\x1b[38;2;0;0;7m{}\x1b[u", "\u{10EEEE}".repeat(20));
        for y in 0..2 {
            next[(1, y)].set_symbol(&row);
            for x in 2..6 {
                mark_covered(&mut next[(x, y)]);
            }
        }
        let sent = |next: &Buffer| updated(&previous, next);
        assert!(!sent(&next).contains(&(1, 1)), "the bug this pins down");
        pin_graphics_anchor_width(&mut next);
        let sent = sent(&next);
        assert_eq!(sent, vec![(1, 0), (1, 1)]);
    }

    #[test]
    fn untouched_graphics_are_left_alone() {
        let mut buf = panels("\x1b[simg");
        let cells = GraphicsCells::capture(&buf);
        buf.set_string(0, 0, "menu", Style::default());
        cells.hold_overdrawn_anchors(&mut buf);
        assert!(!is_skipped(&buf[(2, 1)]) && !is_skipped(&buf[(2, 2)]));
    }

    #[test]
    fn frames_without_graphics_capture_nothing() {
        let mut buf = Buffer::filled(AREA, Cell::new("."));
        mark_covered(&mut buf[(1, 1)]);
        let cells = GraphicsCells::capture(&buf);
        assert!(cells.anchors.is_empty() && cells.covered.is_empty());
    }

    #[test]
    fn kitty_image_data_is_never_held_back() {
        for transmit in ["\x1b_Gq=2,m=0;AAAA\x1b\\", "\x1bPtmux;\x1b\x1b_Gq=2,"] {
            let mut buf = panels(transmit);
            let cells = GraphicsCells::capture(&buf);
            draw_overlay(&mut buf);
            cells.hold_overdrawn_anchors(&mut buf);
            assert!(!is_skipped(&buf[(2, 1)]), "{transmit:?}");
        }
        assert!(!is_kitty_transmit("\x1bPtmux;\x1b\x1b[4X"));
    }
}
