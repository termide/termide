//! The terminal output of the UI, a whole frame at a time.
//!
//! ratatui clears the screen on a resize and flushes that before the frame is
//! laid out, and then flushes again for the cursor: a frame that takes long to
//! lay out leaves the screen blank meanwhile. [`FrameWriter`] keeps what is
//! written while a [`HeldFrame`] lives, flushes included, and then sends it at
//! once, as a synchronized update where the terminal knows them.

use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};

/// Begin and end of a synchronized update (`DECSET 2026`). A terminal that
/// does not know the mode ignores both.
const BEGIN_UPDATE: &[u8] = b"\x1b[?2026h";
const END_UPDATE: &[u8] = b"\x1b[?2026l";

/// There is one screen, so one frame at a time is held.
static HELD: AtomicBool = AtomicBool::new(false);

/// While it lives, a [`FrameWriter`] keeps its output through flushes. Flush
/// the writer once it is dropped.
#[must_use]
pub struct HeldFrame(());

impl HeldFrame {
    pub fn begin() -> Self {
        HELD.store(true, Ordering::Relaxed);
        Self(())
    }
}

impl Drop for HeldFrame {
    fn drop(&mut self) {
        HELD.store(false, Ordering::Relaxed);
    }
}

/// A buffered writer whose flush sends everything written as one update, and
/// waits for the end of a [`HeldFrame`].
pub struct FrameWriter<W: Write> {
    inner: W,
    buffer: Vec<u8>,
}

impl<W: Write> FrameWriter<W> {
    pub fn new(inner: W) -> Self {
        Self {
            inner,
            buffer: Vec::new(),
        }
    }

    fn send(&mut self) -> io::Result<()> {
        if self.buffer.is_empty() {
            return self.inner.flush();
        }
        self.buffer.splice(..0, BEGIN_UPDATE.iter().copied());
        self.buffer.extend_from_slice(END_UPDATE);
        let sent = self.inner.write_all(&self.buffer);
        self.buffer.clear();
        sent?;
        self.inner.flush()
    }
}

impl<W: Write> Write for FrameWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.buffer.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if HELD.load(Ordering::Relaxed) {
            return Ok(());
        }
        self.send()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test for both, as the held frame is the process's.
    #[test]
    fn a_held_frame_is_sent_whole_once_it_ends() {
        let mut out = FrameWriter::new(Vec::new());
        out.write_all(b"now").unwrap();
        out.flush().unwrap();
        assert_eq!(out.inner, b"\x1b[?2026hnow\x1b[?2026l");
        out.inner.clear();

        let held = HeldFrame::begin();
        out.write_all(b"clear ").unwrap();
        out.flush().unwrap();
        out.write_all(b"cells").unwrap();
        out.flush().unwrap();
        assert!(out.inner.is_empty(), "nothing leaves before the end");
        drop(held);
        out.flush().unwrap();
        assert_eq!(out.inner, b"\x1b[?2026hclear cells\x1b[?2026l");
        out.inner.clear();
        out.flush().unwrap();
        assert!(out.inner.is_empty(), "nothing new, nothing sent");
    }
}
