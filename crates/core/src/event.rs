//! Event types for termide application.
//!
//! This module provides:
//! - `Event` - Application-level events (keyboard, mouse, resize)
//! - `EventHandler` - Polling for terminal events
//! - `PanelEvent` - Events emitted by panels to communicate with the application

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{
    self, Event as CrosstermEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent,
    MouseEventKind,
};

/// `true` when the event carries only a modifier key (Shift, Ctrl, Alt,
/// Super) and no key it modifies.
///
/// `REPORT_ALL_KEYS_AS_ESCAPE_CODES` makes the terminal report modifier
/// presses on their own (`CSI 57441 u` … `CSI 57444 u`). Dispatching those
/// would run panel handlers *between* a modifier and the key it modifies —
/// the observable breakage that removed the flag in b37b23b9.
fn is_modifier_only(key: &KeyEvent) -> bool {
    matches!(key.code, KeyCode::Modifier(_))
}

/// `true` when the event is a keypress the application should act on:
/// a Press or Repeat (held-key auto-repeat) that is not a bare modifier.
fn is_dispatchable_key(key: &KeyEvent) -> bool {
    matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) && !is_modifier_only(key)
}

/// Application event
#[derive(Debug, Clone)]
pub enum Event {
    /// Keyboard event
    Key(KeyEvent),
    /// Mouse event
    Mouse(MouseEvent),
    /// Coalesced mouse scroll events (delta: positive=down, negative=up)
    MouseScrollCoalesced {
        /// Original mouse event (for coordinates and modifiers)
        event: MouseEvent,
        /// Combined scroll delta (positive=down, negative=up)
        delta: i32,
    },
    /// Terminal resize event
    Resize(u16, u16),
    /// Tick event (for animations and periodic updates)
    Tick,
    /// Terminal focus lost event
    FocusLost,
    /// Terminal focus gained event
    FocusGained,
    /// Paste event (bracketed paste from terminal)
    Paste(String),
}

/// How long until the next tick is due, or `None` when it is due now.
fn until_tick(last_tick: Instant, now: Instant, tick_rate: Duration) -> Option<Duration> {
    tick_rate
        .checked_sub(now.saturating_duration_since(last_tick))
        .filter(|left| !left.is_zero())
}

/// Where terminal input comes from: crossterm's reader, or a script in tests.
trait InputSource {
    /// Whether an event can be read within `timeout`.
    fn poll(&self, timeout: Duration) -> Result<bool>;
    fn read(&self) -> Result<CrosstermEvent>;
}

/// The terminal's input, read by crossterm.
struct CrosstermInput;

impl InputSource for CrosstermInput {
    fn poll(&self, timeout: Duration) -> Result<bool> {
        Ok(event::poll(timeout)?)
    }

    fn read(&self) -> Result<CrosstermEvent> {
        Ok(event::read()?)
    }
}

/// Event handler for polling terminal events
///
/// A tick is due `tick_rate` after the previous one whether input arrived
/// meanwhile or not: the background work runs on ticks (terminal output,
/// agent streams, watcher events), and a held key or a moving mouse must not
/// starve it. With no input the wait for input simply ends at the deadline,
/// so idling costs nothing more.
pub struct EventHandler {
    tick_rate: Duration,
    /// When the last tick was handed out.
    last_tick: Cell<Instant>,
    /// Events read during coalescing but not yet consumed
    pending_events: RefCell<VecDeque<Event>>,
    source: Box<dyn InputSource>,
}

impl EventHandler {
    /// Create new event handler with specified tick rate
    pub fn new(tick_rate: Duration) -> Self {
        Self::with_source(tick_rate, Box::new(CrosstermInput))
    }

    fn with_source(tick_rate: Duration, source: Box<dyn InputSource>) -> Self {
        Self {
            tick_rate,
            last_tick: Cell::new(Instant::now()),
            pending_events: RefCell::new(VecDeque::new()),
            source,
        }
    }

    /// Update the tick rate (for adaptive idle/active polling)
    pub fn set_tick_rate(&mut self, rate: Duration) {
        self.tick_rate = rate;
    }

    /// Wait for next event: a tick once one is due, otherwise input.
    pub fn next(&self) -> Result<Event> {
        let event = self.next_event()?;
        if matches!(event, Event::Tick) {
            self.last_tick.set(Instant::now());
        }
        Ok(event)
    }

    fn next_event(&self) -> Result<Event> {
        // Input that comes to nothing goes round again, waiting out the rest
        // of the tick: a tick handed out early would run the whole background
        // pipeline and move the next one later.
        loop {
            let Some(wait) = until_tick(self.last_tick.get(), Instant::now(), self.tick_rate)
            else {
                return Ok(Event::Tick);
            };

            // Check pending events first (from previous coalescing)
            if let Some(event) = self.pending_events.borrow_mut().pop_front() {
                return Ok(event);
            }

            if !self.source.poll(wait)? {
                return Ok(Event::Tick);
            }
            if let Some(event) = self.read_input()? {
                return Ok(event);
            }
        }
    }

    /// Read the input waiting: the event it makes, or `None` when it makes
    /// none.
    fn read_input(&self) -> Result<Option<Event>> {
        Ok(match self.source.read()? {
            // Handle Press and Repeat (held-key auto-repeat) so navigation/resize
            // keeps firing while key is down.
            CrosstermEvent::Key(key) if is_dispatchable_key(&key) => {
                Some(self.try_coalesce_paste(key)?)
            }
            // Release from REPORT_EVENT_TYPES, or a bare modifier press from
            // REPORT_ALL_KEYS_AS_ESCAPE_CODES.
            CrosstermEvent::Key(_) => None,
            CrosstermEvent::Mouse(mouse)
                if matches!(
                    mouse.kind,
                    MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                ) =>
            {
                self.coalesce_scroll_events(mouse)?
            }
            CrosstermEvent::Mouse(mouse) if matches!(mouse.kind, MouseEventKind::Drag(_)) => {
                Some(self.coalesce_drag_events(mouse)?)
            }
            CrosstermEvent::Mouse(mouse) => Some(Event::Mouse(mouse)),
            CrosstermEvent::Resize(width, height) => Some(self.coalesce_resizes(width, height)?),
            CrosstermEvent::FocusLost => Some(Event::FocusLost),
            CrosstermEvent::FocusGained => Some(Event::FocusGained),
            CrosstermEvent::Paste(text) => Some(Event::Paste(text)),
        })
    }

    /// Coalesce multiple scroll events into a single MouseScrollCoalesced
    /// event, or none when they cancel out.
    /// This significantly reduces render cycles during fast scrolling.
    fn coalesce_scroll_events(&self, first: MouseEvent) -> Result<Option<Event>> {
        let mut delta: i32 = match first.kind {
            MouseEventKind::ScrollDown => 1,
            MouseEventKind::ScrollUp => -1,
            _ => unreachable!(),
        };

        let (col, row) = (first.column, first.row);

        // Drain queue with zero timeout to collect pending scroll events
        while self.source.poll(Duration::ZERO)? {
            let raw = self.source.read()?;
            match &raw {
                CrosstermEvent::Mouse(m)
                    if m.column == col
                        && m.row == row
                        && matches!(
                            m.kind,
                            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                        ) =>
                {
                    delta += match m.kind {
                        MouseEventKind::ScrollDown => 1,
                        MouseEventKind::ScrollUp => -1,
                        _ => 0,
                    };
                }
                _ => {
                    // Queue non-scroll event for later processing
                    if let Some(ev) = self.convert_crossterm_event(raw) {
                        self.pending_events.borrow_mut().push_back(ev);
                    }
                    break;
                }
            }
        }

        // Scrolls that cancelled out make no event.
        Ok((delta != 0).then_some(Event::MouseScrollCoalesced {
            event: first,
            delta,
        }))
    }

    /// Coalesce multiple drag events into a single event with the latest position.
    /// This prevents processing dozens of intermediate drag positions when the
    /// user moves the mouse quickly, significantly reducing lag over SSH.
    fn coalesce_drag_events(&self, first: MouseEvent) -> Result<Event> {
        let mut latest = first;

        // Drain queue with zero timeout to collect pending drag events
        while self.source.poll(Duration::ZERO)? {
            let raw = self.source.read()?;
            match &raw {
                CrosstermEvent::Mouse(m) if matches!(m.kind, MouseEventKind::Drag(_)) => {
                    latest = *m;
                }
                _ => {
                    // Queue non-drag event for later processing
                    if let Some(ev) = self.convert_crossterm_event(raw) {
                        self.pending_events.borrow_mut().push_back(ev);
                    }
                    break;
                }
            }
        }

        Ok(Event::Mouse(latest))
    }

    /// The last of the sizes waiting: a window dragged by its edge reports many,
    /// and each one laid out draws the whole screen anew.
    fn coalesce_resizes(&self, mut width: u16, mut height: u16) -> Result<Event> {
        while self.source.poll(Duration::ZERO)? {
            let raw = self.source.read()?;
            if let CrosstermEvent::Resize(w, h) = raw {
                (width, height) = (w, h);
            } else {
                // Queued for later, as with drags.
                if let Some(ev) = self.convert_crossterm_event(raw) {
                    self.pending_events.borrow_mut().push_back(ev);
                }
                break;
            }
        }
        Ok(Event::Resize(width, height))
    }

    /// On Windows, pasted text arrives as individual Key events because the console
    /// input API doesn't support bracketed paste. Detect by waiting a few ms after
    /// each character for more input — paste fills the buffer rapidly while typing
    /// has natural gaps. The 5ms wait is imperceptible for typing but enough for
    /// Windows to deliver the full paste buffer.
    fn try_coalesce_paste(&self, first_key: KeyEvent) -> Result<Event> {
        // Only coalesce on Windows - other platforms get native Event::Paste
        if !cfg!(windows) {
            return Ok(Event::Key(first_key));
        }

        // Only coalesce plain character events (Shift is OK for uppercase)
        if first_key.modifiers.contains(KeyModifiers::CONTROL)
            || first_key.modifiers.contains(KeyModifiers::ALT)
            || first_key.modifiers.contains(KeyModifiers::SUPER)
        {
            return Ok(Event::Key(first_key));
        }

        // Must start with a printable character
        let KeyCode::Char(first_ch) = first_key.code else {
            return Ok(Event::Key(first_key));
        };

        // Wait briefly to see if more chars arrive (paste detection).
        // Normal typing: no events within 5ms → return Key immediately.
        // Paste: Windows fills console buffer → events arrive within 5ms.
        if !self.source.poll(Duration::from_millis(5))? {
            return Ok(Event::Key(first_key));
        }

        let mut text = String::new();
        text.push(first_ch);

        // Paste detected — drain all available chars, then keep waiting
        // for more batches (Windows may deliver paste in chunks).
        loop {
            let before = text.len();
            self.collect_paste_chars(&mut text)?;
            // Wait for next batch; stop when no more arrive
            if text.len() == before || !self.source.poll(Duration::from_millis(5))? {
                break;
            }
        }

        Ok(Event::Paste(text))
    }

    /// Drain character-like events from the input buffer with zero timeout.
    fn collect_paste_chars(&self, text: &mut String) -> Result<()> {
        while self.source.poll(Duration::ZERO)? {
            let raw = self.source.read()?;
            match &raw {
                CrosstermEvent::Key(key)
                    if key.kind == KeyEventKind::Press
                        && !is_modifier_only(key)
                        && !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT)
                        && !key.modifiers.contains(KeyModifiers::SUPER) =>
                {
                    match key.code {
                        KeyCode::Char(c) => text.push(c),
                        KeyCode::Enter => text.push('\r'),
                        KeyCode::Tab => text.push('\t'),
                        _ => {
                            if let Some(ev) = self.convert_crossterm_event(raw) {
                                self.pending_events.borrow_mut().push_back(ev);
                            }
                            return Ok(());
                        }
                    }
                }
                CrosstermEvent::Key(_) => continue,
                _ => {
                    if let Some(ev) = self.convert_crossterm_event(raw) {
                        self.pending_events.borrow_mut().push_back(ev);
                    }
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    /// Convert crossterm event to our Event type.
    fn convert_crossterm_event(&self, raw: CrosstermEvent) -> Option<Event> {
        match raw {
            CrosstermEvent::Key(key) if is_dispatchable_key(&key) => Some(Event::Key(key)),
            CrosstermEvent::Key(_) => None, // Ignore Release and bare modifiers
            CrosstermEvent::Mouse(mouse) => Some(Event::Mouse(mouse)),
            CrosstermEvent::Resize(width, height) => Some(Event::Resize(width, height)),
            CrosstermEvent::FocusLost => Some(Event::FocusLost),
            CrosstermEvent::FocusGained => Some(Event::FocusGained),
            CrosstermEvent::Paste(text) => Some(Event::Paste(text)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_event(kind: KeyEventKind) -> CrosstermEvent {
        CrosstermEvent::Key(KeyEvent::new_with_kind(
            KeyCode::Down,
            KeyModifiers::NONE,
            kind,
        ))
    }

    /// Input read from a script: `poll` finds the next event at once, or
    /// sleeps out its timeout when none is left, as the terminal would.
    struct Script(RefCell<VecDeque<CrosstermEvent>>);

    impl InputSource for Script {
        fn poll(&self, timeout: Duration) -> Result<bool> {
            if self.0.borrow().is_empty() {
                std::thread::sleep(timeout);
                Ok(false)
            } else {
                Ok(true)
            }
        }

        fn read(&self) -> Result<CrosstermEvent> {
            Ok(self.0.borrow_mut().pop_front().expect("polled first"))
        }
    }

    fn scripted(rate: Duration, events: Vec<CrosstermEvent>) -> EventHandler {
        EventHandler::with_source(rate, Box::new(Script(RefCell::new(events.into()))))
    }

    fn scroll(kind: MouseEventKind) -> CrosstermEvent {
        CrosstermEvent::Mouse(MouseEvent {
            kind,
            column: 3,
            row: 4,
            modifiers: KeyModifiers::NONE,
        })
    }

    /// Regression: a key's Release (`REPORT_EVENT_TYPES` sends one after
    /// every press) with nothing behind it was handed out as a tick at once,
    /// running the background work early and moving the next tick later.
    #[test]
    fn a_key_release_alone_waits_for_the_tick_when_it_is_due() {
        let rate = Duration::from_millis(40);
        let handler = scripted(rate, vec![key_event(KeyEventKind::Release)]);
        let start = Instant::now();
        assert!(matches!(handler.next().unwrap(), Event::Tick));
        assert!(
            start.elapsed() >= rate,
            "ticked after {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn scrolls_that_cancel_out_wait_for_the_tick_when_it_is_due() {
        let rate = Duration::from_millis(40);
        let handler = scripted(
            rate,
            vec![
                scroll(MouseEventKind::ScrollDown),
                scroll(MouseEventKind::ScrollUp),
            ],
        );
        let start = Instant::now();
        assert!(matches!(handler.next().unwrap(), Event::Tick));
        assert!(
            start.elapsed() >= rate,
            "ticked after {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn only_the_last_of_the_waiting_sizes_is_handed_out() {
        let handler = scripted(
            Duration::from_secs(10),
            vec![
                CrosstermEvent::Resize(100, 30),
                CrosstermEvent::Resize(90, 30),
                CrosstermEvent::Resize(80, 24),
                CrosstermEvent::FocusLost,
                CrosstermEvent::Resize(70, 20),
            ],
        );
        assert!(matches!(handler.next().unwrap(), Event::Resize(80, 24)));
        assert!(matches!(handler.next().unwrap(), Event::FocusLost));
        assert!(matches!(handler.next().unwrap(), Event::Resize(70, 20)));
    }

    /// What follows input that comes to nothing is handed out in order,
    /// with no tick between.
    #[test]
    fn input_after_a_release_or_cancelled_scrolls_comes_next() {
        let handler = scripted(
            Duration::from_secs(10),
            vec![
                key_event(KeyEventKind::Press),
                key_event(KeyEventKind::Release),
                CrosstermEvent::Key(KeyEvent::new_with_kind(
                    KeyCode::Modifier(crossterm::event::ModifierKeyCode::LeftShift),
                    KeyModifiers::SHIFT,
                    KeyEventKind::Press,
                )),
                CrosstermEvent::FocusLost,
                scroll(MouseEventKind::ScrollDown),
                scroll(MouseEventKind::ScrollUp),
                key_event(KeyEventKind::Repeat),
                scroll(MouseEventKind::ScrollDown),
                scroll(MouseEventKind::ScrollDown),
            ],
        );
        assert!(matches!(handler.next().unwrap(), Event::Key(_)));
        assert!(matches!(handler.next().unwrap(), Event::FocusLost));
        assert!(matches!(handler.next().unwrap(), Event::Key(_)));
        assert!(matches!(
            handler.next().unwrap(),
            Event::MouseScrollCoalesced { delta: 2, .. }
        ));
    }

    #[test]
    fn a_tick_is_due_once_its_rate_has_passed() {
        let rate = Duration::from_millis(42);
        let last = Instant::now();
        assert_eq!(until_tick(last, last, rate), Some(rate));
        assert_eq!(
            until_tick(last, last + Duration::from_millis(40), rate),
            Some(Duration::from_millis(2))
        );
        assert_eq!(until_tick(last, last + rate, rate), None);
        assert_eq!(until_tick(last, last + Duration::from_secs(1), rate), None);
    }

    /// Regression: ticks came only when the wait for input timed out, so a
    /// steady stream of input (a held arrow key, a moving mouse) starved the
    /// background work they drive. An overdue tick now goes before input
    /// already waiting, and the input follows.
    #[test]
    fn an_overdue_tick_goes_before_waiting_input() {
        let rate = Duration::from_millis(42);
        let handler = EventHandler::new(rate);
        let key = KeyEvent::new(KeyCode::Down, KeyModifiers::NONE);
        handler
            .pending_events
            .borrow_mut()
            .push_back(Event::Key(key));
        handler
            .pending_events
            .borrow_mut()
            .push_back(Event::Key(key));
        handler
            .last_tick
            .set(Instant::now() - Duration::from_millis(100));

        assert!(matches!(handler.next().unwrap(), Event::Tick));
        // The tick resets the deadline: the input waiting goes next.
        assert!(matches!(handler.next().unwrap(), Event::Key(_)));
        assert!(matches!(handler.next().unwrap(), Event::Key(_)));
    }

    /// Regression: held-key auto-repeat. Under the Kitty keyboard protocol
    /// (`REPORT_EVENT_TYPES`) a held key streams `Repeat` events; they must be
    /// delivered as `Press` — so navigation and panel resize keep firing
    /// while a key is held.
    #[test]
    fn repeat_key_is_treated_as_input() {
        let handler = EventHandler::new(Duration::from_millis(50));
        match handler.convert_crossterm_event(key_event(KeyEventKind::Repeat)) {
            Some(Event::Key(key)) => assert_eq!(key.code, KeyCode::Down),
            other => panic!("Repeat should yield a key event, got {other:?}"),
        }
    }

    #[test]
    fn press_key_is_treated_as_input() {
        let handler = EventHandler::new(Duration::from_millis(50));
        match handler.convert_crossterm_event(key_event(KeyEventKind::Press)) {
            Some(Event::Key(key)) => assert_eq!(key.code, KeyCode::Down),
            other => panic!("Press should yield a key event, got {other:?}"),
        }
    }

    /// `Release` carries no actionable input and must stay filtered out, so a
    /// single key tap still produces exactly one action.
    #[test]
    fn release_key_is_ignored() {
        let handler = EventHandler::new(Duration::from_millis(50));
        assert!(
            handler
                .convert_crossterm_event(key_event(KeyEventKind::Release))
                .is_none(),
            "Release events must be discarded"
        );
    }

    /// Regression: with `REPORT_ALL_KEYS_AS_ESCAPE_CODES` the terminal reports
    /// modifier presses on their own. Dispatching them runs panel handlers
    /// between a modifier and the key it modifies — the breakage that removed
    /// the flag in b37b23b9 ("breaks combinations like Shift+Home").
    #[test]
    fn bare_modifier_press_is_ignored() {
        use crossterm::event::ModifierKeyCode;

        let handler = EventHandler::new(Duration::from_millis(50));
        for modifier in [
            ModifierKeyCode::LeftShift,
            ModifierKeyCode::LeftControl,
            ModifierKeyCode::LeftAlt,
            ModifierKeyCode::LeftSuper,
        ] {
            let raw = CrosstermEvent::Key(KeyEvent::new_with_kind(
                KeyCode::Modifier(modifier),
                KeyModifiers::SHIFT,
                KeyEventKind::Press,
            ));
            assert!(
                handler.convert_crossterm_event(raw).is_none(),
                "bare {modifier:?} press must be discarded"
            );
        }
    }
}

/// Type of git operation to execute in background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitOperationType {
    Push,
    Pull,
    Fetch,
}

/// One checkbox of [`PanelEvent::ShowChecklist`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecklistItem {
    /// What the panel knows the item by; returned when it is left checked.
    pub key: String,
    pub label: String,
    /// The group heading it is listed under; consecutive items share one.
    pub group: String,
    pub checked: bool,
    /// Whether it may be toggled; a locked item shows greyed and keeps its
    /// state.
    pub enabled: bool,
    /// A dim remark after the label (why it is locked, what unchecking it
    /// does), or empty.
    pub note: String,
}

/// A group heading of [`PanelEvent::ShowChecklist`] with more to it than its
/// name: a remark, buttons, a checkbox of its own. A group no item names is
/// still listed, as a heading alone, after the groups the items make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecklistGroup {
    /// The `group` of the items it heads.
    pub name: String,
    /// A dim remark after the heading (a state, a reason), or empty.
    pub note: String,
    pub buttons: Vec<ChecklistButton>,
    /// The heading's own checkbox, for a group no item names: ticked once,
    /// it acts at once as a button does — its key handed to the panel in
    /// [`crate::PanelCommand::ChecklistButton`], the list staying open — and
    /// cannot be unticked. A group with items has their mark instead, and
    /// this is not shown.
    pub switch: Option<ChecklistSwitch>,
}

/// The checkbox of a heading alone (see [`ChecklistGroup::switch`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecklistSwitch {
    /// What the panel knows it by, as a button's `id`.
    pub key: String,
    pub checked: bool,
}

/// A button on a checklist heading. Pressing it — a click, or its key while
/// the cursor is on the heading — leaves the list open and names the button
/// to the panel in [`crate::PanelCommand::ChecklistButton`]; the panel brings
/// the list up to date with what it did through
/// [`PanelEvent::RefreshChecklist`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecklistButton {
    /// What the panel knows the button by.
    pub id: String,
    /// One narrow symbol, drawn in brackets.
    pub icon: String,
    pub key: char,
}

/// What a refresh of an open checklist carries: the same list a panel raised
/// with [`PanelEvent::ShowChecklist`], rebuilt from what is true now. The
/// modal keeps the ticks the user has made and moves only what changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecklistRefresh {
    /// The `action` the panel raised the open list with.
    pub action: String,
    /// The hint line as it reads now; the modal keeps its own when `None`.
    pub prompt: Option<String>,
    pub items: Vec<ChecklistItem>,
    /// The headings as they stand now; a heading no item names is listed as
    /// a heading alone, and one no longer listed takes its items away.
    pub groups: Vec<ChecklistGroup>,
}

/// What a checklist came back with: the keys of the items left checked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChecklistOutcome {
    pub checked: Vec<String>,
}

/// A piece of another panel's text handed to an agent panel: an editor's
/// selection or a terminal's output. The agent's prompt holds it under a
/// short placeholder and splices it in when the message is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSnippet {
    /// Where the text was taken from, for the placeholder and the header.
    pub source: SnippetSource,
    /// The text itself.
    pub text: String,
}

/// Where an [`AgentSnippet`] was taken from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnippetSource {
    /// An editor's selection, over 1-based lines `first..=last` of `path`
    /// (`None` for an unsaved buffer).
    Editor {
        path: Option<PathBuf>,
        first: usize,
        last: usize,
    },
    /// A terminal's output, the `part` of it the snippet holds. `title`
    /// names the terminal in full, `name` short (the program running in
    /// it), for the placeholder.
    Terminal {
        title: String,
        name: String,
        part: TerminalPart,
    },
}

/// Which part of a terminal's output a [`SnippetSource::Terminal`] holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalPart {
    /// The terminal's selection.
    Selection,
    /// The last command the shell ran: its prompt line and its output, of
    /// which the first `omitted` lines are left out. `exit` is its exit
    /// code, when the shell reported one; `None` too while it runs.
    Command {
        running: bool,
        exit: Option<i32>,
        omitted: usize,
    },
    /// The last lines of the screen and the scrollback.
    Tail,
}

/// What an agent panel asks for with [`PanelEvent::WantSnippet`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnippetWanted {
    /// The selection of the editor last used.
    Selection,
    /// The output of the terminal last used.
    Terminal,
}

/// Events emitted by panels to communicate with the application.
#[derive(Debug, Clone)]
pub enum PanelEvent {
    // === General events ===
    /// Request a UI redraw
    NeedsRedraw,

    /// The panel's working directory changed on its own — a `cd` inside a
    /// terminal shell, which no navigation event covers. The app re-collects
    /// panel paths so watched roots and the git panels' repository list follow.
    WorkingDirectoryChanged,

    // === File operations ===
    /// Open a file in the editor (editable mode)
    OpenFile(PathBuf),

    /// Open a file in view-only mode (read-only)
    ViewFile(PathBuf),

    /// Open a file at specific location (for go-to-definition)
    OpenFileAt {
        path: PathBuf,
        line: usize,
        column: usize,
    },

    /// Open a file at a position a language server named: 0-based `line`,
    /// and `character` counted in UTF-16 code units, which the opened buffer
    /// turns into its own grapheme column.
    OpenFileAtLsp {
        path: PathBuf,
        line: usize,
        character: usize,
    },

    /// Execute file in a new terminal
    ExecuteFile(PathBuf),

    /// Start a debugger with the breakpoints set; `file` is the file the
    /// request came from, for a launch that needs no configuration.
    StartDebug { file: Option<PathBuf> },

    /// Open the form that sets up a debug launch, filled in for `file`.
    ConfigureDebug { file: Option<PathBuf> },

    /// Run the last debug launch again, ending the session if it still runs.
    RestartDebug,

    /// Remove every breakpoint of the project.
    ClearBreakpoints,

    /// Restart the language server that handles `file`, with a fresh
    /// budget of automatic restarts.
    RestartLanguageServer { file: PathBuf },

    /// Preview media file (raster image) using native graphics or xdg-open
    PreviewMedia(PathBuf),

    /// Open a binary file in the hex/ASCII viewer (read-only)
    ViewBinary(PathBuf),

    /// Open a local database file (SQLite) in the read-only database viewer.
    ViewDatabase(PathBuf),

    /// Open a binary file in the hex editor (editable)
    EditBinary(PathBuf),

    /// Swap the active panel in place for a hex/ASCII viewer of `path`
    SwapActiveToHex(PathBuf),

    /// Swap the active panel in place for a read-only text editor of `path`
    SwapActiveToText(PathBuf),

    /// Editing was turned off over unsaved work in the editor of `path`
    /// (text or hex): ask whether to save it or discard it first, or keep
    /// editing.
    StopEditingUnsaved(PathBuf),

    /// Open a markdown file in the rendered preview panel (read-only)
    ViewMarkdown(PathBuf),

    /// Swap the active panel in place for the rendered markdown preview of `path`
    SwapActiveToMarkdown(PathBuf),

    /// Open a `.mmd` file in the Mermaid diagram viewer (read-only)
    ViewMermaid(PathBuf),

    /// Swap the active panel in place for the Mermaid diagram view of `path`
    SwapActiveToMermaid(PathBuf),

    /// Open a delimited text file (CSV, TSV) in the table viewer (read-only)
    ViewCsv(PathBuf),

    /// Swap the active panel in place for the table view of `path`
    SwapActiveToCsv(PathBuf),

    /// Request a "Save As" dialog to write in-memory text `content` to a
    /// user-chosen path, seeded with `default_name`. Used by read-only viewers
    /// (e.g. the diagram panel) to export their source to a permanent file.
    SaveContentAs {
        content: String,
        default_name: String,
    },

    /// Navigate the active viewer in place to an `http(s)://` URL (a link
    /// followed inside a fetched page, or a history back/forward step).
    NavigateUrl(String),

    /// Follow a link the user clicked — in the terminal, the agent panel or a
    /// viewer. The app opens it inside, the same way from any panel: an
    /// `http(s)` address fetched into a viewer (an `ftp://` one in the
    /// browser, as the viewer cannot fetch it), a file server's address or a
    /// directory in the file manager, a file by its type as Open… does.
    OpenLink(crate::links::LinkTarget),

    /// Open a link outside termide — a web address in the browser, a file
    /// server's address in the system's handler of its scheme, a local path in its system application. The explicit "external" twin of
    /// [`PanelEvent::OpenLink`]: `O`/`Alt+Enter`/`Alt+Click` in a viewer,
    /// `Ctrl+Alt+Click` in the terminal and the agent panel.
    OpenLinkExternal(crate::links::LinkTarget),

    /// The agent of panel `panel` started a run (`finished: None`) or ended
    /// one, `Some(true)` when it went well: for the plugins that listen.
    AgentRun { panel: u64, finished: Option<bool> },

    /// A link `plugin:<action>` was followed in the plugin panel `panel`:
    /// the app hands `action` to the plugin that owns the panel.
    PluginAction { panel: u64, action: String },

    /// Open an `.html` file in the rendered HTML viewer (read-only)
    ViewHtml(PathBuf),

    /// Swap the active panel in place for the rendered HTML view of `path`
    SwapActiveToHtml(PathBuf),

    /// Open file with system default application (xdg-open)
    OpenExternal(PathBuf),

    /// Open a remote file via VFS (URL format: "sftp://user@host/path")
    OpenRemoteFile(String),

    /// Request close panel (with confirmation if needed)
    ClosePanel,

    // === Modal dialogs ===
    /// Show informational message
    ShowMessage(String),

    /// Open the usage window on the panel's session: its summary as
    /// key/value rows, beside what the project and every project spent.
    ShowSessionUsage { rows: Vec<(String, String)> },

    /// Show error message
    ShowError(String),

    /// The panel waits for the user (a question to answer, long work
    /// finished) and asks to be noticed: the app rings the terminal bell,
    /// unless the panel is the active one in a focused terminal window.
    RequestAttention,

    /// Show confirmation dialog
    ShowConfirm {
        message: String,
        on_confirm: ConfirmAction,
    },

    /// Show input dialog
    ShowInput {
        /// What is asked for: the window's title, so with no colon.
        prompt: String,
        initial_value: String,
        on_submit: InputAction,
    },

    /// Show selection dialog
    ShowSelect {
        title: String,
        options: Vec<String>,
        on_select: SelectAction,
    },

    /// Show a message over a row of buttons, for a question with a few short
    /// answers; the pressed button's index comes back as a selection does,
    /// [`crate::PanelCommand::SelectionMade`], and `Esc` answers nothing.
    ShowChoice {
        title: String,
        message: String,
        buttons: Vec<String>,
        on_select: SelectAction,
    },

    /// Show a list of checkboxes; however it is closed — `Enter`, `Esc`, a
    /// click beside it, a heading button — the keys left checked go back to
    /// the focused panel as [`crate::PanelCommand::ChecklistDone`].
    ShowChecklist {
        title: String,
        /// A hint line under the title (the keys, what a greyed item means).
        prompt: String,
        items: Vec<ChecklistItem>,
        /// Headings with a remark or buttons, and headings with no items.
        groups: Vec<ChecklistGroup>,
        /// Echoed back with the result, so the panel knows which list it was.
        action: String,
    },

    /// Bring a checklist the panel raised with [`PanelEvent::ShowChecklist`]
    /// up to date while it is open, as its state moved under the user — an
    /// MCP server that connected, a tool that arrived. What the user ticked
    /// stays ticked; only what changed moves. Ignored when no list with that
    /// `action` is open, so a panel may raise it whenever it notices.
    RefreshChecklist(ChecklistRefresh),

    // === Status bar ===
    /// Set status bar message
    SetStatusMessage { message: String, is_error: bool },

    /// Name in the status bar what a card of the panel asks. Raised from
    /// `tick`; dropped when the user is looking at the panel, where the
    /// card itself shows it and the bar holds the panel's own chips.
    Announce(String),

    /// Clear status bar message
    ClearStatus,

    // === File watcher ===
    /// `path` was changed on disk by a panel acting for the user (the
    /// agent's `edit` and `write`). Delivered to panels as a filesystem
    /// update at once, without waiting for the watcher, which may also drop
    /// paths under `.gitignore`.
    FileChangedOnDisk(PathBuf),

    // === Git integration ===
    /// Execute git operation (push/pull) in background
    GitOperation {
        operation: GitOperationType,
        repo_path: PathBuf,
    },

    /// Cancel current git operation (kill process)
    CancelGitOperation,

    /// Open git diff panel for repository
    /// If commit_hash is Some, shows diff for that commit; otherwise shows working directory changes
    /// If file_path is Some, filters diff to show only that file
    OpenGitDiff {
        repo_path: PathBuf,
        commit_hash: Option<String>,
        file_path: Option<PathBuf>,
    },

    /// Open the diff panel's review of the changes the agent of `session`
    /// made in the repository at `repo_path`.
    OpenAgentReview { repo_path: PathBuf, session: String },

    /// Open git log panel for repository, showing `branch` (`None` = HEAD)
    OpenGitLog {
        repo_path: PathBuf,
        branch: Option<String>,
    },

    // === Clipboard ===
    /// Copy text to clipboard
    CopyToClipboard(String),

    // === Panel management ===
    /// Open diagnostics panel (e.g., when clicking on diagnostic virtual line)
    OpenDiagnosticsPanel,

    /// Vim mode panel navigation (Ctrl+w h/j/k/l)
    VimPanelNavigation {
        /// Direction to navigate
        direction: VimPanelDirection,
    },

    // === Operations panel ===
    /// Toggle pause/resume for a file operation
    ToggleOperationPause(crate::OperationId),

    /// Show the output of a background command in a terminal panel
    ShowOperationOutput(crate::OperationId),

    /// Take the card of a command that has ended off the panel
    DismissOperation(crate::OperationId),

    /// Open the per-operation popup menu (Pause/Resume/Cancel) anchored
    /// at the operation type icon on its card.
    OpenOperationActionMenu {
        op_id: crate::OperationId,
        anchor_x: u16,
        anchor_y: u16,
    },

    /// Open stash dropdown at button position
    OpenStashDropdown {
        repo_path: PathBuf,
        button_area: ratatui::layout::Rect,
        has_changes: bool,
    },

    /// Open (or refresh) the references panel with LSP find-references results
    OpenReferencesPanel {
        locations: Vec<ReferenceLocation>,
        /// Symbol name for the panel title (e.g. "Config")
        symbol_name: Option<String>,
    },

    /// Open the directory switcher modal (emitted by file manager / terminal panels).
    OpenDirectorySwitcher,

    /// Fork an agent session: copy the session log at `session` and open the
    /// copy in a new agent panel working in `cwd`, leaving the panel that
    /// asked at its own session. Emitted by the agent panel; the app does the
    /// copying, since it owns panel creation and the configuration a new panel
    /// runs on. With `focus`, the copy is compacted on it first, so that only
    /// what bears on it stays in the copy's context.
    ForkAgentSession {
        session: PathBuf,
        cwd: PathBuf,
        focus: Option<String>,
    },

    /// Open the agent session logged at the path: the panel already showing
    /// it comes to the front, else a new agent panel opens on it. Emitted by
    /// the agent panel for a delegated task's session.
    OpenAgentSession(PathBuf),
    /// Show the terminal session `name` of the agent session `session` in
    /// a panel: the one showing it comes to the front, else a terminal panel
    /// opens on it. Closing that panel hands the terminal back to the agent,
    /// still running. Emitted by the agent panel for its strip's row.
    OpenAgentTerminal { session: String, name: String },
    /// The user asked, from the panel that delegated them, to carry these
    /// unfinished delegated tasks on: each runs again out of sight on the
    /// panel's own runner, under the `start_session` call that handed it over, and
    /// answers back there as any background task does.
    RestartDelegates {
        panel: u64,
        items: Vec<DelegateRestart>,
    },
    /// Show the unfinished delegated task of the agent panel `panel` over the
    /// layout, as it stopped, with a button that carries it on: the panel
    /// already on its session comes to the front instead. Emitted by the
    /// agent panel for the task's row.
    ViewUnfinishedDelegate {
        panel: u64,
        delegate: DelegateRestart,
    },
    /// A delegated task carried on in a panel of its own after termide closed
    /// is over: its answer goes back to the panel holding the session that
    /// delegated it. `parent_session` names that session, since panel numbers
    /// do not survive a restart; `from` is the delegate's own session, where
    /// the answer stays if no panel holds the parent.
    DelegateAnswerToParent {
        parent_session: String,
        from: PathBuf,
        agent: String,
        text: String,
    },

    /// Bring forward the agent panel following the task that the
    /// `start_session` call `call` of the agent panel `panel` handed over, else open one on
    /// it while it runs. Emitted by the agent panel when its row for a
    /// running task is clicked, or `o` pressed on its block.
    FocusDelegate { panel: u64, call: String },

    /// Open an agent panel beside the others, without taking the focus, on
    /// the task that the `start_session` call `call` of the agent panel
    /// `panel` asked to show in one (`show` `panel`): following it while it runs, else on
    /// its `session` log. Emitted by the delegating panel on its tick.
    ShowDelegate {
        panel: u64,
        call: String,
        session: Option<PathBuf>,
    },

    /// Move the view shown over the layout into a panel of its own beside
    /// the others. Emitted by an agent panel shown over the layout.
    DockOverlay,

    /// Bring forward the agent panel with this number, if it is still open.
    /// Emitted by a panel following another agent's task when its input, which
    /// names the delegating agent, is clicked: focus goes back to that agent.
    FocusAgentPanel(u64),

    /// Hand `AgentSnippet` to the agent panel last used, opening one when
    /// none is, and focus it. Emitted by an editor or a terminal for its
    /// "Send to agent" action.
    SendToAgent(AgentSnippet),

    /// Fetch what `wanted` names from the editor or terminal last used and
    /// hand it to the agent panel `panel`. Emitted by an agent panel when
    /// `@selection` or `@term` is picked in its `@` list.
    WantSnippet { panel: u64, wanted: SnippetWanted },

    /// Let the user pick another working directory for a fresh agent panel
    /// working in `cwd`, on the session log at `session`. On a pick the app
    /// moves the log to the new directory's sessions and reopens the panel
    /// there in place, since the panel's tools, agents and hooks are all
    /// resolved from its directory.
    ChangeAgentCwd {
        session: Option<PathBuf>,
        cwd: PathBuf,
    },

    /// The connection to `url` (password-free) was refused; `attempt` says
    /// which password it used. `key` is the encrypted SSH private key whose
    /// passphrase it wants instead of the account's password. See
    /// [`crate::credentials`].
    CredentialsRequired {
        url: String,
        attempt: crate::CredentialAttempt,
        key: Option<PathBuf>,
    },

    /// The connection to `url` succeeded with the password last provided.
    CredentialsAccepted { url: String },
}

/// A single file location from LSP find-references.
/// An unfinished delegated task to carry on, as its own log left it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegateRestart {
    /// The delegate's name.
    pub agent: String,
    /// Its session log, which holds what it did before.
    pub session: PathBuf,
    /// The id of the `start_session` call that handed it over.
    pub call: String,
    /// The task as it was handed over, asked again and named in the answer.
    pub task: String,
}

#[derive(Debug, Clone)]
pub struct ReferenceLocation {
    pub path: PathBuf,
    pub line: usize,
    pub column: usize,
}

/// Direction for Vim panel navigation (Ctrl+w h/j/k/l).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VimPanelDirection {
    /// Navigate left (Ctrl+w h)
    Left,
    /// Navigate down (Ctrl+w j)
    Down,
    /// Navigate up (Ctrl+w k)
    Up,
    /// Navigate right (Ctrl+w l)
    Right,
}

/// Confirmation dialog actions.
#[derive(Debug, Clone)]
pub enum ConfirmAction {
    /// Quit application
    QuitApplication,

    /// Cancel a running background operation
    CancelOperation(crate::OperationId),

    /// Replace every content-search match in the file manager with this text.
    ReplaceInContent(String),

    /// Save the active binary (hex) editor's pending edits to disk.
    SaveBinary,

    /// A confirmation a panel raised for itself. On accept the answer is
    /// delivered back to the focused panel as
    /// [`crate::PanelCommand::Confirmed`] with this action string; on cancel
    /// nothing happens. The panel-side counterpart of
    /// [`InputAction::Custom`] and [`SelectAction::Custom`].
    Custom(String),
}

/// Input dialog actions.
#[derive(Debug, Clone)]
pub enum InputAction {
    /// Open a path (or, later, URL) typed in a viewer's "go to" prompt,
    /// routed to the appropriate viewer by type. Relative paths resolve
    /// against `base_dir`.
    ViewPath { base_dir: PathBuf },

    /// Text a panel asked for itself; the entered value comes back as
    /// `PanelCommand::InputSubmitted` carrying this action string.
    Custom(String),

    /// Rename LSP symbol at position
    RenameSymbol {
        file_path: PathBuf,
        line: usize,
        column: usize,
    },
}

/// Selection dialog actions.
#[derive(Debug, Clone)]
pub enum SelectAction {
    /// Custom selection action
    Custom(String),
}

/// File conflict resolution options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictResolution {
    /// Overwrite the destination file
    Overwrite,

    /// Skip this file
    Skip,

    /// Rename the file
    Rename,

    /// Overwrite all remaining files
    OverwriteAll,

    /// Skip all remaining files
    SkipAll,

    /// Rename all remaining files with auto-generated names
    RenameAll,

    /// Cancel the entire operation
    Cancel,
}
