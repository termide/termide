//! The visible conversation: items mirrored from agent events and their
//! rendered lines, cached per item so a streaming token re-renders one
//! message rather than the whole history.

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;
use termide_agent_core::{
    DecidedBy, Lasting, PermissionNote, ToolCall, ToolResultMessage, UserMessage,
};
use termide_core::ThemeColors;
use termide_panel_image::inline::{fit_cells, picture_key, picture_size};
use termide_panel_markdown::{render_markdown_with, render_streamed, StreamedHead};
use termide_richtext::{Builder, DiagramFold, RowCopy};

use crate::pan::DiagramSpot;

mod find;
mod rows;
pub(crate) use find::Hit;
pub(crate) use rows::*;

/// Lines of tool output shown when a call is expanded.
const EXPANDED_OUTPUT_LINES: usize = 60;
/// A block whose foldable content is this many lines or fewer is shown in full,
/// without a fold marker or fold logic — there is nothing to save by hiding it.
const FOLD_THRESHOLD: usize = 5;
/// A collapsed content block shows this many lines from the top, then the
/// "… N more lines" marker, then [`FOLD_TAIL_LINES`] from the bottom — the
/// ellipsis sits between the first line and the last few, as a tool call shows.
const FOLD_HEAD_LINES: usize = 1;
/// Lines shown from the bottom of a collapsed content block; with
/// [`FOLD_HEAD_LINES`] they sum to [`FOLD_THRESHOLD`], so a foldable block
/// (more than that many lines) always hides at least one.
const FOLD_TAIL_LINES: usize = FOLD_THRESHOLD - FOLD_HEAD_LINES;
/// Lines of a collapsed user message shown before it is cut off.
const USER_PREVIEW_LINES: usize = FOLD_THRESHOLD;

/// The collapsed head/tail split every foldable content block shares: the
/// index where the shown tail begins, and how many lines are hidden between
/// the head and that tail. Only meaningful when the block is foldable
/// (`total > FOLD_THRESHOLD`), where `hidden >= 1`.
fn fold_split(total: usize) -> (usize, usize) {
    let tail_start = total.saturating_sub(FOLD_TAIL_LINES);
    let hidden = tail_start.saturating_sub(FOLD_HEAD_LINES);
    (hidden, tail_start)
}

/// When reasoning and tool calls fold to their one-line headline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FoldMode {
    /// Folded from the start, while they are still running.
    #[default]
    Immediately,
    /// In full while they run, folded once they finish.
    OnFinish,
    /// Never folded; every block shows in full.
    Never,
}

/// Whether `item` is still being produced: reasoning that is streaming, or a
/// tool call that has not returned. Unless blocks fold immediately, a live
/// block shows in full whatever its fold flag says; the flag takes effect
/// once it finishes.
fn is_live(item: &Item) -> bool {
    match item {
        Item::Thinking { streaming, .. } | Item::Assistant { streaming, .. } => *streaming,
        // A restored call that never got a result carries its time, so it is
        // not mistaken for a running one.
        Item::Tool { result, at, .. } => result.is_none() && at.is_empty(),
        _ => false,
    }
}

/// Whether `call` hands work to a delegate, followed from the panel while it
/// runs: a `start_session` that runs one, or a `task` in a log written before
/// `start_session` took its place.
pub(crate) fn is_delegation(call: &ToolCall) -> bool {
    call.name == "task" || termide_agent_core::starts_delegate(call)
}

/// Whether `item` has detail worth folding away. A live block never folds. A
/// finished tool call or reasoning folds to its one-line headline, so any
/// output, a multi-line command or any reasoning is worth hiding; other blocks
/// fold only past
/// [`FOLD_THRESHOLD`] lines. A block with nothing to hide shows in full and
/// ignores the collapse flag, so it carries no fold marker.
fn is_foldable(item: &Item, fold: FoldMode) -> bool {
    if is_live(item)
        && !(fold == FoldMode::Immediately
            && matches!(item, Item::Thinking { .. } | Item::Tool { .. }))
    {
        return false;
    }
    match item {
        // What a command expanded to folds under the command whatever its size.
        Item::User {
            text,
            command: Some(_),
            ..
        } => !text.trim().is_empty(),
        // A picture folds to its card, however short the words with it.
        Item::User { text, images, .. } => {
            !images.is_empty() || text.trim().lines().count() > FOLD_THRESHOLD
        }
        Item::System { text } => text.trim().lines().count() > FOLD_THRESHOLD,
        // Finished reasoning folds to its first line, so any of it has detail
        // worth hiding: the rest of the text and the full cost lines.
        Item::Thinking { text, .. } => !text.trim().is_empty(),
        Item::Tool {
            call, result, live, ..
        } => {
            // A running call's output so far counts too: it folds away when
            // blocks fold immediately.
            let output = match result {
                Some(result) => !result.plain_text().trim().is_empty(),
                None => live.as_ref().is_some_and(|live| !live.trim().is_empty()),
            };
            let command = shell_command(call).map_or(0, |c| c.lines().count());
            output || command > 1
        }
        // The answer's text is always shown in full; only the diagrams in it
        // fold, each to a one-line card. A fence is a cheap first look:
        // `render_item` confirms a diagram is drawn from it.
        Item::Assistant { text, .. } => has_mermaid_fence(text),
        Item::Notice { .. } | Item::RunEnd { .. } => false,
    }
}

/// Whether `text` opens a ```` ```mermaid ```` code block.
fn has_mermaid_fence(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim_start();
        line.strip_prefix("```")
            .or_else(|| line.strip_prefix("~~~"))
            .is_some_and(|rest| {
                rest.trim_start_matches(['`', '~'])
                    .trim()
                    .eq_ignore_ascii_case("mermaid")
            })
    })
}

/// The card a folded diagram shows in place of its `rows`.
fn diagram_card(rows: usize) -> String {
    format!("mermaid {}", termide_i18n::t().agent_more_lines(rows))
}

/// Fold to a card every diagram of more than `taller_than` rows.
fn fold_diagrams(taller_than: usize) -> Option<DiagramFold> {
    Some(DiagramFold {
        card: diagram_card,
        taller_than,
    })
}

/// Whether `item` is an annotation — a notice or a run's closing line — rather
/// than a block: it marks a moment in the flow, never folds, and the chat
/// cursor passes over it.
fn is_annotation(item: &Item) -> bool {
    matches!(item, Item::Notice { .. } | Item::RunEnd { .. })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Info,
    Warn,
    Error,
}

/// The prefill/generation cost of a finished model turn, split into the two
/// phases for the `⏫` (prefill) and `✍️` (generation) meta lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cost {
    pub prefill_ms: u32,
    pub gen_ms: u32,
    /// Input tokens (the prompt processed during prefill).
    pub input: u64,
    /// Output tokens the model generated.
    pub output: u64,
}

/// The call id of a command the user ran by hand. Such a command shows as a
/// `shell` call block, though the agent never made the call; the id is what
/// tells the two apart, and no model-issued id takes this form.
pub(crate) const USER_COMMAND_ID: &str = "user-command";

/// Whether `call` is a command the user ran by hand rather than the agent's.
pub(crate) fn is_user_command(call: &ToolCall) -> bool {
    call.id == USER_COMMAND_ID
}

/// The call id and name of another agent's message. It shows as a step —
/// `& Receiving reply from lead · …` — not as the user's plate, so it never
/// reads as the user's words; no model-issued call takes this id.
pub(crate) const PEER_MESSAGE_ID: &str = "agent-message";
pub(crate) const PEER_MESSAGE_TOOL: &str = "agent_message";

/// Whether `call` is another agent's message rather than a call.
pub(crate) fn is_peer_message(call: &ToolCall) -> bool {
    call.id == PEER_MESSAGE_ID
}

/// The block of a message: a command the user ran by hand, another agent's
/// message, or the user's own words, headed by the `/name args` that
/// produced them.
pub(crate) fn user_item(user: &UserMessage, at: String, duration_ms: Option<u32>) -> Item {
    if let Some(item) = user_command_item(user, at.clone(), duration_ms) {
        return item;
    }
    if let Some(item) = peer_message_item(user, at.clone()) {
        return item;
    }
    Item::User {
        text: user.plain_text(),
        at,
        command: user.command.clone(),
        images: user
            .images()
            .map(|(media_type, data)| (media_type.to_string(), data.to_string()))
            .collect(),
    }
}

/// The step of another agent's message: who sent it, from which panel, what
/// it is, and its text folded under it. `None` for a message of the user's.
fn peer_message_item(user: &UserMessage, at: String) -> Option<Item> {
    let origin = user.origin.as_ref()?;
    let text = user.plain_text();
    let subject = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim()
        .to_string();
    let call = ToolCall {
        id: PEER_MESSAGE_ID.into(),
        name: PEER_MESSAGE_TOOL.into(),
        arguments: serde_json::json!({
            "agent": origin.agent,
            "kind": origin.kind.as_str(),
            "panel": origin.panel,
            "subject": subject,
        }),
        extra_content: None,
    };
    let result = ToolResultMessage::text(&call, text);
    Some(Item::Tool {
        call,
        result: Some(result),
        live: None,
        at,
        duration_ms: None,
        waited_ms: None,
        waiting: false,
    })
}

/// The first line of another agent's message that has text, for a title.
pub(crate) fn peer_message_subject(item: &Item) -> Option<String> {
    match item {
        Item::Tool { call, .. } if is_peer_message(call) => {
            call.arguments["subject"].as_str().map(str::to_string)
        }
        _ => None,
    }
}

/// The block of a command the user ran by hand: a `shell` call with what it
/// printed, as the agent's own shell calls show. `None` for any message that
/// is not one.
pub(crate) fn user_command_item(
    user: &UserMessage,
    at: String,
    duration_ms: Option<u32>,
) -> Option<Item> {
    let command = user.ran.as_ref()?;
    let call = ToolCall {
        id: USER_COMMAND_ID.into(),
        name: "shell".into(),
        arguments: serde_json::json!({ "command": command }),
        extra_content: None,
    };
    let output = user.plain_text();
    let result = if user.ran_failed {
        ToolResultMessage::error(&call, output)
    } else {
        ToolResultMessage::text(&call, output)
    };
    Some(Item::Tool {
        call,
        result: Some(result),
        live: None,
        at,
        duration_ms,
        waited_ms: None,
        waiting: false,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    User {
        text: String,
        /// Local wall-clock time the message was sent, e.g. `21:03:14`.
        at: String,
        /// The `/name args` typed when a template, script or skill produced
        /// `text`: the block's headline, with `text` folded under it.
        command: Option<String>,
        /// The pictures sent with it, as `(media type, base64 data)`.
        images: Vec<(String, String)>,
    },
    /// The system prompt in effect, shown (folded by default) at the start of a
    /// session and whenever it changes before a new message. Marked with `#`.
    System {
        text: String,
    },
    /// The model's reasoning, its own block above the answer, marked with `@`.
    Thinking {
        text: String,
        streaming: bool,
        /// Local wall-clock time the reasoning finished (its meta's "when").
        at: String,
        /// The turn's cost; the reasoning block shows the prefill part (`⏫`).
        cost: Option<Cost>,
    },
    Assistant {
        text: String,
        streaming: bool,
        error: Option<String>,
        /// Local wall-clock time the turn finished (the meta line's "when").
        at: String,
        /// The turn's prefill/generation cost, once it has finished.
        cost: Option<Cost>,
        /// The whole run's time from the request, when this answer closed a
        /// run that finished cleanly (`✻`); otherwise a closing annotation
        /// carries it.
        run_ms: Option<u32>,
    },
    Tool {
        call: ToolCall,
        result: Option<ToolResultMessage>,
        /// Accumulated output while the tool is still running.
        live: Option<String>,
        /// Local wall-clock time the call finished.
        at: String,
        /// How long the call took, in ms, once it has finished (`🕒`).
        duration_ms: Option<u32>,
        /// How long the call waited on a permission answer, in ms, kept apart
        /// from its own duration (`‖`).
        waited_ms: Option<u32>,
        /// The permission question is still up: the wait ticks and stands out.
        waiting: bool,
    },
    Notice {
        text: String,
        kind: NoticeKind,
    },
    /// The closing line of a run that did not end on a clean answer: how long
    /// it took from the request, or — for a pause — how long the pause has
    /// lasted (ticking while it does).
    RunEnd {
        /// How long the run took, or the pause has lasted, in ms.
        elapsed_ms: u32,
        /// Local wall-clock time the run finished.
        at: String,
        /// Whether the run ended without an error or an abort.
        ok: bool,
        /// The run stopped at a `/pause`, resumable with `/continue`.
        paused: bool,
        /// The pause is still on: its line ticks and its `‖` stands out, as
        /// the live run clock does; once it ends both rest, dimmed.
        live: bool,
        /// The run was cut off: the panel or termide closed while it ran.
        cut: bool,
    },
}

struct Cached {
    width: u16,
    /// Whether the item folds at this width (see [`render_item`]).
    foldable: bool,
    /// Whether a diagram shows as a card only for being too tall: the item
    /// is unfolded, and unfolding it by hand shows the diagram whole.
    capped: bool,
    lines: Vec<Line<'static>>,
    /// The links the item marks up, on its own lines.
    links: Vec<RowLink>,
    /// How each of `lines` reads when copied.
    copy: Vec<RowCopy>,
    /// The pictures drawn over its lines, on its own lines.
    pictures: Vec<PictureSpot>,
    /// The diagrams too wide for it, on its own lines.
    wide_diagrams: Vec<DiagramSpot>,
}

/// How pictures are laid out: the size of a terminal cell in pixels and the
/// most rows one takes. Without it (no graphics) a picture is a one-row card.
/// A picture is centred in the columns it may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureLayout {
    pub cell_px: (u16, u16),
    pub max_rows: u16,
}

/// Columns a picture is drawn in from, under its block's text.
pub(crate) const PICTURE_INDENT: u16 = 2;

/// Where a picture goes on the rendered lines: `rows` rows from `line`,
/// `cols` wide from column `col` (at least [`PICTURE_INDENT`]); the rows
/// hold a placeholder the picture is drawn over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PictureSpot {
    pub line: usize,
    pub col: u16,
    pub cols: u16,
    pub rows: u16,
    /// The picture's [`termide_panel_image::inline::picture_key`].
    pub key: u64,
    /// The item it belongs to, and which of the item's pictures it is.
    pub item: usize,
    pub ordinal: usize,
}

/// How an item is shown: what of it is folded, and how pictures lay out.
#[derive(Clone, Copy)]
struct ItemView {
    collapsed: bool,
    artifacts_folded: bool,
    pinned: bool,
    fold: FoldMode,
    pictures: Option<PictureLayout>,
    artifact_rows: Option<u16>,
    /// All of a call's output, however long.
    whole: bool,
}

impl ItemView {
    /// An item with nothing of it folded or cut, as a search reads it.
    fn whole(fold: FoldMode) -> Self {
        Self {
            collapsed: false,
            artifacts_folded: false,
            pinned: true,
            fold,
            pictures: None,
            artifact_rows: None,
            whole: true,
        }
    }
}

/// The pictures `item` carries, as `(media type, base64 data)`.
fn item_pictures(item: &Item) -> Vec<(&str, &str)> {
    match item {
        Item::Tool {
            result: Some(result),
            ..
        } => result.images().collect(),
        Item::User { images, .. } => images
            .iter()
            .map(|(media_type, data)| (media_type.as_str(), data.as_str()))
            .collect(),
        _ => Vec::new(),
    }
}

/// What a picture is called on its card: its format and size, `PNG 1280×800`.
fn picture_label(media_type: &str, size: Option<(u32, u32)>) -> String {
    let format = media_type
        .rsplit('/')
        .next()
        .unwrap_or(media_type)
        .to_uppercase();
    match size {
        Some((w, h)) => format!("{format} {w}×{h}"),
        None => format,
    }
}

/// A lit stretch of a link: `(line, start, end)`, a `[start, end)` column
/// range on a flattened line.
pub(crate) type LinkRegion = (usize, usize, usize);

/// A link a block marks up rather than writes out — a Markdown
/// `[text](href)` in an answer, a tool call's path or URL in its wrapped
/// headline — as a `[start, end)` column range on one of the rendered lines.
/// A link wrapped over several lines is several of these sharing an `id`.
/// A web address or path written out in plain text is found on its row
/// instead (`select::link_at`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RowLink {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    /// The target as the block gives it: a URL, or a path that may be
    /// relative to the working directory.
    pub href: String,
    /// Which link of its block the region belongs to.
    pub id: usize,
}

#[derive(Default)]
pub struct Transcript {
    items: Vec<Item>,
    /// When reasoning and tool calls fold; `Never` shows everything
    /// expanded.
    fold: FoldMode,
    /// Whether each item hides its detail (thinking / full output / the rest
    /// of a long message). Parallel to `items`. The assistant's answer always
    /// shows; collapsing only folds its thinking away.
    collapsed: Vec<bool>,
    /// Whether each item's fold was set by hand, parallel to `items`: until
    /// it is, a diagram too tall for the panel shows as a card
    /// ([`Transcript::set_artifact_rows`]).
    pinned: Vec<bool>,
    /// Whether each item's diagrams and pictures are folded to cards,
    /// parallel to `items`. A fresh block shows them whatever its own fold;
    /// they fold with the block when it is folded by hand.
    artifacts_folded: Vec<bool>,
    /// How pictures lay out; `None` shows each as a card.
    picture_layout: Option<PictureLayout>,
    /// The most rows a diagram takes before it shows as a card instead,
    /// unless its block was unfolded by hand; `None` sets no limit.
    artifact_rows: Option<u16>,
    /// Whether an item laid out so far carries a picture.
    any_pictures: bool,
    cache: Vec<Option<Cached>>,
    /// The finished part of the streaming answer, rendered: each delta lays
    /// out only the rest.
    stream_head: Option<StreamedHead>,
    /// Flattened lines of every item, then the live footer. Rebuilt from the
    /// first item that changed (`dirty_from`) onwards: a streamed delta or a
    /// spinner frame touches only the tail, so a long session is not copied
    /// again each frame.
    flat: Vec<Line<'static>>,
    /// The first flattened line of each item laid out, parallel to `items`
    /// once [`Transcript::lines`] has run.
    item_start: Vec<usize>,
    /// How many flattened lines the items take, the live footer after them.
    items_end: usize,
    /// The first item whose flattened lines are stale; `items.len()` when
    /// only the live footer is, `None` when nothing is.
    dirty_from: Option<usize>,
    /// Item index per flattened line, for click-to-expand.
    line_item: Vec<usize>,
    /// How each flattened line reads when copied.
    flat_copy: Vec<RowCopy>,
    /// The marked-up links on the flattened lines, with their item.
    flat_links: Vec<(usize, RowLink)>,
    /// The pictures on the flattened lines.
    flat_pictures: Vec<PictureSpot>,
    /// The diagrams too wide for the panel, on the flattened lines.
    flat_diagrams: Vec<DiagramSpot>,
    /// How far each item's diagrams are panned, by their ordinal in the
    /// item; parallel to `items`. Kept across widths, clamped when read.
    pans: Vec<Vec<usize>>,
    /// Live footer lines appended after the last item while the agent works
    /// (the ticking generation and clock meta with the spinner); empty when
    /// idle.
    live_footer: Vec<Line<'static>>,
    /// The width the items were last laid out at; 0 before that.
    width: u16,
    /// The search under way (see [`find`]).
    search: Option<find::TextSearch>,
    /// The item shown whole for the match in it, whatever its fold.
    revealed: Option<usize>,
}

impl Transcript {
    /// Set when blocks fold from now on. Blocks already pushed keep their
    /// fold flag, but whether a live one can fold follows the mode, so each
    /// is laid out again.
    pub fn set_fold(&mut self, fold: FoldMode) {
        if self.fold == fold {
            return;
        }
        self.fold = fold;
        for index in 0..self.cache.len() {
            self.invalidate(index);
        }
    }

    /// The delegates still running — `start_session` calls, or `task` ones
    /// in a log carried on from before it took their place: each one's
    /// index, call and the delegate's progress so far.
    pub(crate) fn running_tasks(&self) -> Vec<(usize, &ToolCall, Option<&str>)> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| match item {
                Item::Tool { call, live, .. } if is_delegation(call) && is_live(item) => {
                    Some((index, call, live.as_deref()))
                }
                _ => None,
            })
            .collect()
    }

    /// The index of the block of the call `id`.
    pub(crate) fn index_of_call(&self, id: &str) -> Option<usize> {
        self.items
            .iter()
            .rposition(|item| matches!(item, Item::Tool { call, .. } if call.id == id))
    }

    #[must_use]
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn push(&mut self, item: Item) {
        // Everything folds by default except an annotation (a notice, a run's
        // closing line);
        // an item's primary content still shows, only its detail is hidden.
        // Set never to fold, nothing does.
        // A fresh answer shows its diagrams; they fold once scrolled away.
        let collapsed = self.fold != FoldMode::Never
            && !is_annotation(&item)
            && !matches!(item, Item::Assistant { .. });
        self.items.push(item);
        self.collapsed.push(collapsed);
        self.pinned.push(false);
        self.artifacts_folded.push(false);
        self.pans.push(Vec::new());
        self.cache.push(None);
        // The block before may gain the gap an answer leaves before a step.
        self.mark_dirty(self.items.len().saturating_sub(2));
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.collapsed.clear();
        self.pinned.clear();
        self.artifacts_folded.clear();
        self.pans.clear();
        self.any_pictures = false;
        self.cache.clear();
        self.stream_head = None;
        self.flat.clear();
        self.line_item.clear();
        self.flat_copy.clear();
        self.flat_links.clear();
        self.flat_pictures.clear();
        self.flat_diagrams.clear();
        self.item_start.clear();
        self.items_end = 0;
        self.dirty_from = Some(0);
        self.revealed = None;
        if let Some(search) = &mut self.search {
            search.clear();
        }
    }

    fn invalidate(&mut self, index: usize) {
        if let Some(slot) = self.cache.get_mut(index) {
            *slot = None;
        }
        if let Some(search) = &mut self.search {
            search.forget(index);
        }
        self.mark_dirty(index);
    }

    /// Note that the flattened lines from item `index` on are stale.
    fn mark_dirty(&mut self, index: usize) {
        self.dirty_from = Some(self.dirty_from.map_or(index, |from| from.min(index)));
    }

    /// Set the live footer shown after the last block while the agent works
    /// (the generation and clock meta with the spinner). An empty vector
    /// removes it. Only the footer is laid out again, not the blocks above.
    pub fn set_live_footer(&mut self, footer: Vec<Line<'static>>) {
        if footer != self.live_footer {
            self.live_footer = footer;
            self.mark_dirty(self.items.len());
        }
    }

    /// Append reasoning to the streaming thinking block, starting one if the
    /// last item is not already a streaming thinking block.
    pub fn stream_thinking(&mut self, delta: &str) {
        if let Some(index) = self.items.len().checked_sub(1) {
            if let Item::Thinking {
                text,
                streaming: true,
                ..
            } = &mut self.items[index]
            {
                text.push_str(delta);
                self.invalidate(index);
                return;
            }
        }
        self.push(Item::Thinking {
            text: delta.to_string(),
            streaming: true,
            at: String::new(),
            cost: None,
        });
    }

    /// Append answer text to the streaming assistant block, starting one if the
    /// last item is not already a streaming assistant block.
    pub fn stream_answer(&mut self, delta: &str) {
        if let Some(index) = self.items.len().checked_sub(1) {
            if let Item::Assistant {
                text,
                streaming: true,
                ..
            } = &mut self.items[index]
            {
                text.push_str(delta);
                self.invalidate(index);
                return;
            }
        }
        self.push(Item::Assistant {
            text: delta.to_string(),
            streaming: true,
            error: None,
            at: String::new(),
            cost: None,
            run_ms: None,
        });
    }

    fn last_streaming(&self, is_thinking: bool) -> Option<usize> {
        self.items.iter().rposition(|item| match item {
            Item::Thinking { streaming, .. } => is_thinking && *streaming,
            Item::Assistant { streaming, .. } => !is_thinking && *streaming,
            _ => false,
        })
    }

    /// Close the streaming reasoning block, if one is open, giving it its
    /// completion time and cost. Returns whether a reasoning block was closed,
    /// so the caller can decide where the prefill indicator belongs.
    pub fn finish_thinking(&mut self, at: &str, cost: Option<Cost>) -> bool {
        let Some(index) = self.last_streaming(true) else {
            return false;
        };
        if let Item::Thinking {
            streaming,
            at: current_at,
            cost: current_cost,
            ..
        } = &mut self.items[index]
        {
            *streaming = false;
            *current_at = at.to_string();
            *current_cost = cost;
        }
        self.invalidate(index);
        true
    }

    /// Finish the turn: complete the streaming answer with the authoritative
    /// message. When `drop_if_empty` is set (a reasoning block above already
    /// carries the turn's meta) and there is no answer text and no error, no
    /// answer block is created — the reasoning block stands for the turn. A whole
    /// message that arrives without a `MessageStart` (an external agent's
    /// failure, for one) is appended as it is. Close the reasoning block first
    /// with [`Transcript::finish_thinking`].
    pub fn finish_assistant(
        &mut self,
        text: String,
        error: Option<String>,
        cost: Option<Cost>,
        at: String,
        drop_if_empty: bool,
    ) {
        // The finished answer renders whole, folding what it folds.
        self.stream_head = None;
        if let Some(index) = self.last_streaming(false) {
            // A streaming answer that turns out empty (only whitespace deltas,
            // as before a tool call) leaves no block behind.
            if text.trim().is_empty() && error.is_none() {
                self.items.remove(index);
                self.collapsed.remove(index);
                self.pinned.remove(index);
                self.artifacts_folded.remove(index);
                self.pans.remove(index);
                self.cache.remove(index);
                if let Some(search) = &mut self.search {
                    search.remove(index);
                }
                if self.is_revealed(index) {
                    self.revealed = None;
                }
                // The block before may lose the gap it left before this one.
                self.mark_dirty(index.saturating_sub(1));
                return;
            }
            if let Item::Assistant {
                text: current,
                streaming,
                error: current_error,
                cost: current_cost,
                at: current_at,
                ..
            } = &mut self.items[index]
            {
                *current = text;
                *streaming = false;
                *current_error = error;
                *current_cost = cost;
                *current_at = at;
                self.invalidate(index);
                return;
            }
        }
        if drop_if_empty && text.trim().is_empty() && error.is_none() {
            return;
        }
        self.push(Item::Assistant {
            text,
            streaming: false,
            error,
            at,
            cost,
            run_ms: None,
        });
    }

    /// Rewrite the notice at `index` in place; `false` when there is none
    /// there (the transcript was cleared since).
    pub fn replace_notice(&mut self, index: usize, text: String, kind: NoticeKind) -> bool {
        let Some(item @ Item::Notice { .. }) = self.items.get_mut(index) else {
            return false;
        };
        *item = Item::Notice { text, kind };
        self.invalidate(index);
        true
    }

    pub fn with_tool(&mut self, call_id: &str, f: impl FnOnce(&mut Item)) -> bool {
        let found = self
            .items
            .iter()
            .rposition(|item| matches!(item, Item::Tool { call, .. } if call.id == call_id));
        let Some(index) = found else {
            return false;
        };
        f(&mut self.items[index]);
        self.invalidate(index);
        true
    }

    /// Set how long the running call has waited on a permission answer,
    /// `waiting` while the question is still up. Returns whether the shown
    /// line changed (whole seconds, so a redraw a second is enough).
    pub fn set_tool_wait(&mut self, ms: u32, still: bool) -> bool {
        let Some(index) = self
            .items
            .iter()
            .rposition(|item| matches!(item, Item::Tool { result: None, .. }))
        else {
            return false;
        };
        let Item::Tool {
            waited_ms, waiting, ..
        } = &mut self.items[index]
        else {
            return false;
        };
        let changed = *waiting != still || waited_ms.is_none_or(|shown| shown / 1000 != ms / 1000);
        *waited_ms = Some(ms);
        *waiting = still;
        if changed {
            self.invalidate(index);
        }
        changed
    }

    /// How long the call `call_id` waited on a permission answer.
    #[must_use]
    pub fn tool_wait(&self, call_id: &str) -> Option<u32> {
        self.items.iter().rev().find_map(|item| match item {
            Item::Tool {
                call, waited_ms, ..
            } if call.id == call_id => *waited_ms,
            _ => None,
        })
    }

    /// How long the call `call_id` took, once it has finished.
    #[must_use]
    pub fn tool_duration(&self, call_id: &str) -> Option<u32> {
        self.items.iter().rev().find_map(|item| match item {
            Item::Tool {
                call, duration_ms, ..
            } if call.id == call_id => *duration_ms,
            _ => None,
        })
    }

    /// Close a run. One that ended on an answer whose own status says how the
    /// run went — a clean answer after a clean run, a failed one after a
    /// failed run — takes its total on that answer's meta, beside the time
    /// and the status it already shows. Any other (paused, ended on a tool
    /// call, aborted after an answer) gets a closing line that says how it
    /// ended.
    pub fn end_run(&mut self, elapsed_ms: u32, at: &str, ok: bool, paused: bool) {
        if !paused {
            if let Some(index) = self.items.len().checked_sub(1) {
                if let Item::Assistant {
                    streaming: false,
                    error,
                    run_ms,
                    ..
                } = &mut self.items[index]
                {
                    if error.is_none() == ok {
                        *run_ms = Some(elapsed_ms);
                        self.invalidate(index);
                        return;
                    }
                }
            }
        }
        self.push(Item::RunEnd {
            elapsed_ms,
            at: at.to_string(),
            ok,
            paused,
            live: paused,
            cut: false,
        });
    }

    /// Set the length of the pause the transcript ends on, while it lasts.
    /// Returns whether the shown line changed (it shows whole seconds, so a
    /// redraw a second is enough).
    pub fn set_pause_length(&mut self, ms: u32) -> bool {
        let Some(index) = self.live_pause() else {
            return false;
        };
        let Item::RunEnd {
            elapsed_ms,
            live: true,
            ..
        } = &mut self.items[index]
        else {
            return false;
        };
        if *elapsed_ms / 1000 == ms / 1000 {
            *elapsed_ms = ms;
            return false;
        }
        *elapsed_ms = ms;
        self.invalidate(index);
        true
    }

    /// End the pause the transcript ends on at `ms` long: its line keeps that
    /// length and rests, dimmed.
    pub fn finish_pause(&mut self, ms: u32) {
        let Some(index) = self.live_pause() else {
            return;
        };
        if let Item::RunEnd {
            elapsed_ms,
            live: live @ true,
            ..
        } = &mut self.items[index]
        {
            *elapsed_ms = ms;
            *live = false;
            self.invalidate(index);
        }
    }

    /// Whether flattened line `line` shows the pause the transcript ends on.
    #[must_use]
    pub fn is_live_pause_line(&self, line: usize) -> bool {
        self.live_pause()
            .is_some_and(|index| self.item_at_line(line) == Some(index))
    }

    /// The pause line the transcript ends on while the pause lasts: past
    /// the notices said during it — a switch of model, connection or agent —,
    /// which leave the pause standing.
    fn live_pause(&self) -> Option<usize> {
        let index = self
            .items
            .iter()
            .rposition(|item| !matches!(item, Item::Notice { .. }))?;
        matches!(self.items[index], Item::RunEnd { live: true, .. }).then_some(index)
    }

    /// Flip whether item `index` shows its detail. A small block has no detail
    /// to hide, so it does not fold.
    pub fn toggle_expanded(&mut self, index: usize) -> bool {
        if !self.foldable(index) {
            return false;
        }
        if index >= self.collapsed.len() {
            return false;
        }
        if self.fold_revealed(index) {
            return true;
        }
        // An answer whose diagram is a card for its height unfolds it whole
        // rather than folding.
        if !self.capped(index) {
            self.collapsed[index] = !self.collapsed[index];
        }
        self.pin(index);
        self.invalidate(index);
        true
    }

    /// Mark item `index`'s fold as set by hand: its diagrams and pictures
    /// follow the fold it was given, whatever their height.
    fn pin(&mut self, index: usize) {
        if let Some(slot) = self.pinned.get_mut(index) {
            *slot = true;
        }
        if let Some(slot) = self.artifacts_folded.get_mut(index) {
            *slot = self.collapsed[index];
        }
    }

    /// Whether an item laid out so far carries a picture.
    #[must_use]
    pub fn has_pictures(&self) -> bool {
        self.any_pictures
    }

    /// Set how pictures lay out, laying out again the items that carry one.
    pub fn set_picture_layout(&mut self, layout: Option<PictureLayout>) {
        if self.picture_layout == layout {
            return;
        }
        self.picture_layout = layout;
        for index in 0..self.items.len() {
            if !item_pictures(&self.items[index]).is_empty() {
                self.invalidate(index);
            }
        }
    }

    /// Set the most rows a diagram takes before it shows as a card, laying
    /// out again the answers that may draw one.
    pub fn set_artifact_rows(&mut self, rows: Option<u16>) {
        if self.artifact_rows == rows {
            return;
        }
        self.artifact_rows = rows;
        for index in 0..self.items.len() {
            if matches!(&self.items[index], Item::Assistant { text, .. } if has_mermaid_fence(text))
            {
                self.invalidate(index);
            }
        }
    }

    /// Whether item `index`, unfolded and never folded by hand, shows a
    /// diagram as a card only for its height (see [`Cached::capped`]).
    fn capped(&self, index: usize) -> bool {
        !self.pinned[index]
            && !self.is_revealed(index)
            && !self.collapsed[index]
            && matches!(self.cache.get(index), Some(Some(cached)) if cached.capped)
    }

    /// The pictures on the flattened lines, as last laid out.
    pub(crate) fn pictures(&self) -> &[PictureSpot] {
        &self.flat_pictures
    }

    /// The diagrams too wide for the panel on the flattened lines, as last
    /// laid out.
    pub(crate) fn wide_diagrams(&self) -> &[DiagramSpot] {
        &self.flat_diagrams
    }

    /// How far `spot` is panned, within its width.
    pub(crate) fn pan_of(&self, spot: &DiagramSpot) -> usize {
        self.pans
            .get(spot.item)
            .and_then(|pans| pans.get(spot.index))
            .map_or(0, |&pan| pan.min(spot.max_pan()))
    }

    /// Pan `spot` to `to` columns, within its width. Returns whether it
    /// moved, so a pan against an edge redraws nothing.
    pub(crate) fn set_pan(&mut self, spot: &DiagramSpot, to: usize) -> bool {
        let to = to.min(spot.max_pan());
        if self.pan_of(spot) == to {
            return false;
        }
        let Some(pans) = self.pans.get_mut(spot.item) else {
            return false;
        };
        if pans.len() <= spot.index {
            pans.resize(spot.index + 1, 0);
        }
        pans[spot.index] = to;
        true
    }

    /// Pan `spot` by `delta` columns, as [`Transcript::set_pan`].
    pub(crate) fn pan_by(&mut self, spot: &DiagramSpot, delta: isize) -> bool {
        let to = self.pan_of(spot).saturating_add_signed(delta);
        self.set_pan(spot, to)
    }

    /// The base64 data of picture `ordinal` of item `item`.
    pub(crate) fn picture_data(&self, item: usize, ordinal: usize) -> Option<&str> {
        let item = self.items.get(item)?;
        item_pictures(item).get(ordinal).map(|(_, data)| *data)
    }

    /// Picture `ordinal` of item `item`, as `(media type, base64 data)`.
    pub(crate) fn picture(&self, item: usize, ordinal: usize) -> Option<(&str, &str)> {
        item_pictures(self.items.get(item)?).get(ordinal).copied()
    }

    /// The picture laid out over column `col` of flattened line `line`.
    pub(crate) fn picture_at(&self, line: usize, col: usize) -> Option<PictureSpot> {
        self.flat_pictures.iter().copied().find(|spot| {
            (spot.line..spot.line + usize::from(spot.rows)).contains(&line)
                && (usize::from(spot.col)..usize::from(spot.col + spot.cols)).contains(&col)
        })
    }

    /// Show (`expanded` true) or hide the detail of item `index`; false when
    /// it does not fold or already is that way.
    pub fn set_expanded(&mut self, index: usize, expanded: bool) -> bool {
        if !self.foldable(index) {
            return false;
        }
        if self.is_revealed(index) {
            return !expanded && self.fold_revealed(index);
        }
        if expanded && self.capped(index) {
            self.pin(index);
            self.invalidate(index);
            return true;
        }
        match self.collapsed.get_mut(index) {
            Some(slot) if *slot == expanded => {
                *slot = !expanded;
                self.pin(index);
                self.invalidate(index);
                true
            }
            _ => false,
        }
    }

    /// Expand (`value` true) or collapse every foldable item at once.
    pub fn set_all_expanded(&mut self, value: bool) {
        if let Some(index) = self.revealed.filter(|_| !value) {
            self.fold_revealed(index);
        }
        for index in 0..self.items.len() {
            if is_annotation(&self.items[index]) {
                continue;
            }
            if self.collapsed[index] == value
                || self.artifacts_folded[index] == value
                || (value && self.capped(index))
            {
                self.collapsed[index] = !value;
                self.pin(index);
                self.invalidate(index);
            }
        }
    }

    /// Whether item `index` is foldable and shows its detail.
    #[cfg(test)]
    pub(crate) fn is_expanded(&self, index: usize) -> bool {
        self.foldable(index) && !self.collapsed.get(index).copied().unwrap_or(true)
    }

    /// Whether any foldable item is currently expanded.
    #[must_use]
    pub fn any_expanded(&self) -> bool {
        self.items.iter().enumerate().any(|(index, _)| {
            self.foldable(index) && (!self.collapsed[index] || self.is_revealed(index))
        })
    }

    /// Whether item `index` folds: as last laid out, since a block whose
    /// unfolded form is a single row at that width has nothing to fold.
    fn foldable(&self, index: usize) -> bool {
        match self.cache.get(index) {
            Some(Some(cached)) => cached.foldable,
            _ => self
                .items
                .get(index)
                .is_some_and(|item| is_foldable(item, self.fold)),
        }
    }

    /// Whether the chat cursor can stop on item `index`. A notice (an error,
    /// say) can be selected and copied; a run's closing line only marks the
    /// end, so selection passes over it.
    #[must_use]
    pub fn is_selectable(&self, index: usize) -> bool {
        self.items
            .get(index)
            .is_some_and(|item| !matches!(item, Item::RunEnd { .. }))
    }

    /// The nearest selectable item at or before `index`, else after it.
    #[must_use]
    pub fn selectable_near(&self, index: usize) -> Option<usize> {
        let index = index.min(self.items.len().checked_sub(1)?);
        (0..=index)
            .rev()
            .chain(index + 1..self.items.len())
            .find(|&i| self.is_selectable(i))
    }

    /// Item index shown on flattened line `line`.
    #[must_use]
    pub fn item_at_line(&self, line: usize) -> Option<usize> {
        self.line_item.get(line).copied()
    }

    /// The flattened lines of item `index` that hold its content, without the
    /// rule or blank gap it opens with and the gap it ends with, so a
    /// highlight covers the block and not its surroundings.
    #[must_use]
    pub fn content_lines_of(&self, index: usize) -> Option<(usize, usize)> {
        let first = self.first_line_of(index)?;
        let mut last = first;
        while self.item_at_line(last + 1) == Some(index) {
            last += 1;
        }
        let (lead, trail) = match self.items.get(index)? {
            Item::User { .. } => (1, 1),
            Item::System { .. } => (1, 0),
            Item::Assistant { .. } => (1, usize::from(self.gap_after(index))),
            Item::Thinking { .. }
            | Item::Tool { .. }
            | Item::Notice { .. }
            | Item::RunEnd { .. } => (0, 0),
        };
        let (first, last) = (first + lead, last.saturating_sub(trail));
        (first <= last).then_some((first, last))
    }

    /// The first flattened line of item `index`, for scrolling it into view.
    #[must_use]
    pub fn first_line_of(&self, index: usize) -> Option<usize> {
        // A block with no lines has none; the line at its start is the next
        // block's — or the live footer's, which counts as the last block's.
        let start = *self.item_start.get(index)?;
        (self.line_item.get(start) == Some(&index)).then_some(start)
    }

    /// Lay out every item at `width` (re-rendering only what changed) and
    /// return the flattened lines.
    ///
    /// The items are laid out with [`ThemeColors::SLOTS`], so nothing cached
    /// depends on the theme: a change of theme re-renders no item, and the
    /// lines drawn take the theme's colors through
    /// [`termide_richtext::resolve_slots_in`]. A long session would otherwise
    /// lay out its whole history again when the theme turns light or dark.
    pub fn lines(&mut self, width: u16) -> &[Line<'static>] {
        let width = width.max(1);
        self.width = width;
        for index in 0..self.items.len() {
            let stale = match &self.cache[index] {
                Some(cached) => cached.width != width,
                None => true,
            };
            if stale {
                let view = if self.is_revealed(index) {
                    ItemView {
                        pictures: self.picture_layout,
                        ..ItemView::whole(self.fold)
                    }
                } else {
                    ItemView {
                        collapsed: self.collapsed[index],
                        artifacts_folded: self.artifacts_folded[index],
                        pinned: self.pinned[index],
                        fold: self.fold,
                        pictures: self.picture_layout,
                        artifact_rows: self.artifact_rows,
                        whole: false,
                    }
                };
                let cached = render_item(
                    &self.items[index],
                    view,
                    width,
                    &ThemeColors::SLOTS,
                    false,
                    &mut self.stream_head,
                );
                self.any_pictures |= !item_pictures(&self.items[index]).is_empty();
                self.cache[index] = Some(cached);
                self.mark_dirty(index);
            }
        }
        if let Some(from) = self.dirty_from.take() {
            // Keep what the blocks before `from` laid out; each flattened
            // list holds its entries in block order.
            let from = from.min(self.items.len()).min(self.item_start.len());
            let cut = self.item_start.get(from).copied().unwrap_or(self.items_end);
            self.item_start.truncate(from);
            self.flat.truncate(cut);
            self.line_item.truncate(cut);
            self.flat_copy.truncate(cut);
            let kept = self.flat_links.partition_point(|(item, _)| *item < from);
            self.flat_links.truncate(kept);
            let kept = self.flat_pictures.partition_point(|spot| spot.item < from);
            self.flat_pictures.truncate(kept);
            let kept = self.flat_diagrams.partition_point(|spot| spot.item < from);
            self.flat_diagrams.truncate(kept);
            for (index, cached) in self.cache.iter().enumerate().skip(from) {
                self.item_start.push(self.flat.len());
                if let Some(cached) = cached {
                    let base = self.flat.len();
                    self.flat_diagrams
                        .extend(cached.wide_diagrams.iter().map(|spot| DiagramSpot {
                            line: base + spot.line,
                            item: index,
                            ..*spot
                        }));
                    self.flat_pictures
                        .extend(cached.pictures.iter().map(|spot| PictureSpot {
                            line: base + spot.line,
                            item: index,
                            ..*spot
                        }));
                    self.flat_links.extend(cached.links.iter().map(|link| {
                        let line = base + link.line;
                        (
                            index,
                            RowLink {
                                line,
                                ..link.clone()
                            },
                        )
                    }));
                    self.flat.extend(cached.lines.iter().cloned());
                    self.flat_copy.extend(cached.copy.iter().copied());
                    self.line_item
                        .extend(std::iter::repeat_n(index, cached.lines.len()));
                    if !cached.lines.is_empty() && self.gap_after(index) {
                        self.flat.push(Line::default());
                        self.flat_copy.push(RowCopy::default());
                        self.line_item.push(index);
                    }
                }
            }
            self.items_end = self.flat.len();
            for line in &self.live_footer {
                self.flat.push(line.clone());
                self.flat_copy.push(RowCopy::default());
                self.line_item.push(self.items.len().saturating_sub(1));
            }
        }
        self.read_items();
        &self.flat
    }

    /// Whether a blank line follows item `index`: an answer is set apart
    /// from the step after it, unless that step opens with a gap or rule of
    /// its own, or is the closing line of the run the answer ended.
    fn gap_after(&self, index: usize) -> bool {
        matches!(self.items[index], Item::Assistant { .. })
            && matches!(
                self.items.get(index + 1),
                Some(Item::Thinking { .. } | Item::Tool { .. } | Item::Notice { .. })
            )
    }

    /// The file an artifact card on flattened line `line` links to, as its
    /// call gave the path.
    #[must_use]
    pub(crate) fn card_at(&self, line: usize) -> Option<&str> {
        self.flat_links
            .iter()
            .find(|(_, link)| link.line == line && link.id == CARD_LINK)
            .map(|(_, link)| link.href.as_str())
    }

    /// The marked-up link under display column `col` of flattened line
    /// `line`, with every region of it — a link wrapped over several lines
    /// is lit whole.
    #[must_use]
    pub(crate) fn link_at(&self, line: usize, col: usize) -> Option<(String, Vec<LinkRegion>)> {
        let (item, hit) = self
            .flat_links
            .iter()
            .find(|(_, link)| link.line == line && (link.start..link.end).contains(&col))?;
        let regions = self
            .flat_links
            .iter()
            .filter(|(i, link)| i == item && link.id == hit.id)
            .map(|(_, link)| (link.line, link.start, link.end))
            .collect();
        Some((hit.href.clone(), regions))
    }

    /// The flattened lines as last laid out by [`Transcript::lines`].
    #[must_use]
    pub fn rendered(&self) -> &[Line<'static>] {
        &self.flat
    }

    /// How each of [`Transcript::rendered`]'s lines reads when copied.
    #[must_use]
    pub(crate) fn rendered_copy(&self) -> &[RowCopy] {
        &self.flat_copy
    }

    #[must_use]
    pub fn line_count(&self) -> usize {
        self.flat.len()
    }
}

/// The mark of a paused run, on its closing line and in the state strip.
pub(crate) const PAUSED_GLYPH: &str = "‖";

/// The glyph of a run's total time: the live clock at rest, on the answer that
/// closed the run or on its closing line.
pub(crate) const RUN_GLYPH: &str = termide_config::constants::TICK_GLYPH;

/// The text of a run's closing line after its glyph: `3m41s · 21:03:41`, or
/// the duration alone for a pause, which carries no time of day.
pub(crate) fn run_end_text(elapsed_ms: u32, at: &str) -> String {
    if at.is_empty() {
        fmt_dur(elapsed_ms)
    } else {
        format!("{} · {at}", fmt_dur(elapsed_ms))
    }
}

/// One-line description of a call's arguments: the command for `shell`, the
/// path for file tools, the URL or query for web tools, compact JSON
/// otherwise.
#[must_use]
pub fn summarize_call(call: &ToolCall, max_chars: usize) -> String {
    let text = match call.name.as_str() {
        "shell" => call.arguments["command"].as_str().unwrap_or("").to_string(),
        "read" | "edit" | "write" => call.arguments["path"].as_str().unwrap_or("").to_string(),
        "fetch" => call.arguments["url"].as_str().unwrap_or("").to_string(),
        "web_search" => call.arguments["query"].as_str().unwrap_or("").to_string(),
        _ => match &call.arguments {
            Value::Object(map) if map.is_empty() => String::new(),
            other => other.to_string(),
        },
    };
    let text = text.replace('\n', " ");
    let max_chars = max_chars.max(8);
    if text.chars().count() > max_chars {
        let cut: String = text.chars().take(max_chars - 1).collect();
        format!("{cut}…")
    } else {
        text
    }
}

#[cfg(test)]
mod tests;
