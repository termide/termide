//! Input handling: keys, mouse, pastes and the clipboard, the prompt's
//! history, completion of slash commands and `@` mentions, and scrolling.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use termide_agent_core::{CommandScript, ToolResultMessage, UserMessage};
use termide_core::{
    AgentSnippet, KeyChord, LinkTarget, Panel, PanelEvent, SnippetSource, SnippetWanted,
    TerminalPart,
};
use termide_ui::textarea::TextArea;
use termide_ui::{ChoiceAction, CompletionAction, CompletionItem, CompletionList, FieldEdit};

use crate::slash::user_skill_description;
use crate::{
    pan, select, transcript, AgentPanel, BannerHit, FoldMode, Item, NoticeKind, Offer, Paste,
    RunButton, ViewButton, BUILTINS, NEW_SESSION_ACTION, RENAME_ACTION, RESUME_ACTION,
};

/// A paste past either bound is held as a short placeholder rather than
/// inlined, so a big block does not swamp the prompt box.
pub(crate) const PASTE_MAX_CHARS: usize = 2000;
pub(crate) const PASTE_MAX_LINES: usize = 5;

/// The path a tool result saved its full raw log to, if it did.
pub(crate) fn full_log_path(result: &ToolResultMessage) -> Option<std::path::PathBuf> {
    result
        .details
        .as_ref()?
        .get("full_output_path")?
        .as_str()
        .map(std::path::PathBuf::from)
}

/// The log of the delegate's session a `start_session` result names.
pub(crate) fn delegate_session(result: &ToolResultMessage) -> Option<std::path::PathBuf> {
    result
        .details
        .as_ref()?
        .get(termide_agent_core::SUBAGENT_SESSION_KEY)?
        .as_str()
        .map(std::path::PathBuf::from)
}

/// The span an `@`-file mention occupies on one input line, from the `@`
/// (`start`) to the cursor (`end`), in character columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MentionSpan {
    row: usize,
    start: usize,
    end: usize,
}

/// The `@` entries that stand for another panel's text rather than a file.
const SNIPPET_MENTIONS: [(&str, SnippetWanted); 2] = [
    ("@selection", SnippetWanted::Selection),
    ("@term", SnippetWanted::Terminal),
];

/// What the `@` entry `value` stands for, when it is one of
/// [`SNIPPET_MENTIONS`] rather than a path.
fn snippet_wanted(value: &str) -> Option<SnippetWanted> {
    SNIPPET_MENTIONS
        .iter()
        .find(|(mention, _)| *mention == value)
        .map(|(_, wanted)| *wanted)
}

/// The [`SNIPPET_MENTIONS`] that `prefix`, the text after `@`, begins.
pub(crate) fn snippet_completions(prefix: &str) -> Vec<CompletionItem> {
    let t = termide_i18n::t();
    SNIPPET_MENTIONS
        .iter()
        .filter(|(mention, _)| mention[1..].starts_with(prefix))
        .map(|(mention, wanted)| {
            let description = match wanted {
                SnippetWanted::Selection => t.agent_mention_selection(),
                SnippetWanted::Terminal => t.agent_mention_term(),
            };
            CompletionItem::new(mention.to_string()).with_description(description.to_string())
        })
        .collect()
}

/// A snippet as it stands in the prompt and as the model reads it: the
/// placeholder's label, and the text with a header saying where it is
/// from, fenced. A path under `cwd` is given from there.
pub(crate) fn snippet_text(snippet: &AgentSnippet, cwd: &std::path::Path) -> (String, String) {
    let t = termide_i18n::t();
    let body = snippet.text.trim_end_matches('\n');
    let (label, header) = match &snippet.source {
        SnippetSource::Editor { path, first, last } => {
            let span = if first == last {
                first.to_string()
            } else {
                format!("{first}-{last}")
            };
            let lines = if first == last { "line" } else { "lines" };
            match path {
                Some(path) => {
                    let shown = path.strip_prefix(cwd).unwrap_or(path).display().to_string();
                    (
                        t.agent_snippet_selection_fmt(&format!("{shown}:{span}")),
                        format!("Selected in {shown}, {lines} {span}:"),
                    )
                }
                None => (
                    t.agent_snippet_selection_fmt(&span),
                    format!("Selected in an unsaved editor buffer, {lines} {span}:"),
                ),
            }
        }
        SnippetSource::Terminal { title, name, part } => {
            let count = body.lines().count();
            let label = t.agent_snippet_terminal_fmt(name, &t.agent_paste_lines_fmt(count));
            let header = match *part {
                TerminalPart::Selection => format!("Selected in the terminal \"{title}\":"),
                TerminalPart::Tail => {
                    format!("The last {count} lines of the terminal \"{title}\":")
                }
                TerminalPart::Command {
                    running,
                    exit,
                    omitted,
                } => {
                    let mut notes = Vec::new();
                    if running {
                        notes.push("still running".to_string());
                    } else if let Some(code) = exit {
                        notes.push(format!("exit code {code}"));
                    }
                    if omitted > 0 {
                        notes.push(format!("the first {omitted} lines of its output left out"));
                    }
                    let notes = if notes.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", notes.join("; "))
                    };
                    format!(
                        "The last command in the terminal \"{title}\", at its prompt, and its output{notes}:"
                    )
                }
            };
            (label, header)
        }
    };
    // A fence longer than any run of backticks inside cannot be closed by it.
    let longest = body.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    (label, format!("{header}\n{fence}\n{body}\n{fence}\n"))
}

/// Files and directories under `root` matching `prefix` (the text after `@`),
/// as completion items: a relative path each, directories ending in `/`,
/// ranked by fuzzy match on the path as the open prompt ranks them. The walk
/// leaves out what git ignores, `.git` and `.termide`, and hidden entries
/// unless `prefix` starts with `.`; it is budgeted, so it stays cheap on
/// every keystroke even in a large tree.
pub(crate) fn file_completions(root: &std::path::Path, prefix: &str) -> Vec<CompletionItem> {
    use termide_ui::fuzzy::{rank, Query};

    const MAX_RESULTS: usize = 50;
    const MAX_VISITED: usize = 4000;

    let mut candidates = termide_walk::project_entries(root, prefix.starts_with('.'), MAX_VISITED);
    // Shortest paths first, so an empty or loose query offers the top of the
    // tree before its depths.
    candidates.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));

    let mut query = Query::fuzzy_path(prefix);
    rank(candidates.iter().map(|path| query.score(path)))
        .into_iter()
        .take(MAX_RESULTS)
        .map(|i| {
            let path = &candidates[i];
            let matched = query.positions(path).unwrap_or_default();
            CompletionItem::new(path.clone())
                .with_label(path.clone())
                .with_matched(matched)
        })
        .collect()
}

/// The picture files `text` names, when it names nothing else: one path or
/// several, each on its own line or separated by spaces, as a terminal types
/// files dropped onto it — quoted, or with spaces escaped by `\`. A
/// relative path is taken from `cwd`. `None` when any part is not an
/// existing picture file.
pub(crate) fn picture_paths(text: &str, cwd: &std::path::Path) -> Option<Vec<std::path::PathBuf>> {
    let text = text.trim();
    if text.is_empty() || text.len() > 8192 {
        return None;
    }
    let is_picture = |path: &std::path::Path| {
        termide_ui::clipboard::picture_kind(path).is_some() && path.is_file()
    };
    let resolve = |word: &str| {
        let word = word.strip_prefix("file://").unwrap_or(word);
        let path = std::path::Path::new(word);
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            cwd.join(path)
        };
        is_picture(&path).then_some(path)
    };
    // One path per line first, so a path with a bare space still counts.
    let lines: Option<Vec<_>> = text.lines().map(|line| resolve(line.trim())).collect();
    if lines.is_some() {
        return lines;
    }
    let words = split_words(text)?;
    words.iter().map(|word| resolve(word)).collect()
}

/// `text` split into words as a shell splits them: on unquoted whitespace,
/// with `'…'`, `"…"` and `\` escapes taken out. `None` for an unclosed quote.
fn split_words(text: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut quote: Option<char> = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') | (None, '\\') => {
                word.push(chars.next()?);
                in_word = true;
            }
            (Some(_), c) => word.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                in_word = true;
            }
            (None, c) if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            (None, c) => {
                word.push(c);
                in_word = true;
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    if in_word {
        words.push(word);
    }
    Some(words)
}

impl AgentPanel {
    /// The prompt box's text area. The input bar holds exactly one multi-line
    /// field, so both accessors always resolve.
    pub(crate) fn input_area(&self) -> &TextArea {
        self.input
            .multiline(0)
            .expect("agent input is a multiline field")
    }

    pub(crate) fn input_area_mut(&mut self) -> &mut TextArea {
        self.input
            .multiline_mut(0)
            .expect("agent input is a multiline field")
    }

    /// Clear the prompt box; shell mode, if on, stays.
    pub(crate) fn clear_input(&mut self) {
        self.input.set_field_text(0, "");
        self.pastes.clear();
        self.paste_seq = 0;
    }

    /// Insert pasted `text` at the cursor: a small paste inline, a large one as
    /// a short `[#n pasted …]` placeholder whose full content is spliced back
    /// in on [`AgentPanel::submit`].
    pub(crate) fn paste(&mut self, text: &str) {
        // A dropped or pasted path to a picture attaches the picture, as a
        // terminal types the path of a file dragged onto it.
        if let Some(paths) = picture_paths(text, &self.cwd) {
            let pictures: Vec<_> = paths
                .iter()
                .filter_map(|path| termide_ui::clipboard::picture_from_path(path))
                .collect();
            if pictures.len() == paths.len() {
                for picture in pictures {
                    self.attach_picture(picture);
                }
                return;
            }
        }
        let lines = text.lines().count();
        let large = text.chars().count() > PASTE_MAX_CHARS || lines > PASTE_MAX_LINES;
        if !large {
            self.input_area_mut().insert_str(text);
            return;
        }
        // Pasting the same block again unmasks it: the placeholder the first
        // paste left gives way to the full text, to read or edit in place.
        let input = self.input_text();
        if let Some(last) = self.pastes.last() {
            if last.text == text && input.contains(&last.placeholder) {
                let unmasked = input.replacen(&last.placeholder, text, 1);
                self.pastes.pop();
                self.set_input(&unmasked);
                return;
            }
        }
        self.paste_seq += 1;
        let t = termide_i18n::t();
        let label = if lines > 1 {
            t.agent_paste_lines_fmt(lines)
        } else {
            t.agent_paste_chars_fmt(text.chars().count())
        };
        let placeholder = t.agent_paste_placeholder_fmt(self.paste_seq, &label);
        self.input_area_mut().insert_str(&placeholder);
        self.pastes.push(Paste {
            placeholder,
            text: text.to_string(),
            picture: None,
        });
    }

    /// Hold `picture` for the next message, a `[#n pasted image W×H]`
    /// placeholder standing for it at the cursor.
    pub(crate) fn attach_picture(&mut self, picture: termide_ui::clipboard::Picture) {
        self.paste_seq += 1;
        let t = termide_i18n::t();
        let label = t.agent_paste_image_fmt(picture.width, picture.height);
        let placeholder = t.agent_paste_placeholder_fmt(self.paste_seq, &label);
        self.input_area_mut().insert_str(&placeholder);
        self.pastes.push(Paste {
            placeholder,
            text: String::new(),
            picture: Some(picture),
        });
    }

    /// Hold another panel's text for the next message under a
    /// `[#n selection …]` or `[#n terminal …]` placeholder on a line of its
    /// own at the cursor, spliced in with a header on send as a large paste
    /// is; focus goes to the prompt.
    pub fn attach_snippet(&mut self, snippet: AgentSnippet) {
        self.chat_focus = false;
        let (label, text) = snippet_text(&snippet, &self.cwd);
        self.paste_seq += 1;
        let placeholder = format!("[#{} {label}]", self.paste_seq);
        let cursor = self.input_area().cursor();
        let line = self
            .input_area()
            .lines()
            .get(cursor.row)
            .cloned()
            .unwrap_or_default();
        let before: String = line.chars().take(cursor.col).collect();
        if !before.trim().is_empty() {
            self.input_area_mut().insert('\n');
        }
        self.input_area_mut().insert_str(&placeholder);
        self.input_area_mut().insert('\n');
        self.pastes.push(Paste {
            placeholder,
            text,
            picture: None,
        });
        self.after_edit();
    }

    /// The pictures whose placeholder is still in `text`, as `(media_type,
    /// base64 data)`: one whose placeholder was deleted is dropped with it.
    pub(crate) fn held_pictures(&self, text: &str) -> Vec<(String, String)> {
        self.pastes
            .iter()
            .filter(|paste| text.contains(&paste.placeholder))
            .filter_map(|paste| paste.picture.as_ref())
            .map(|picture| (picture.media_type.clone(), picture.data.clone()))
            .collect()
    }

    /// Copy the prompt's selection to the clipboard. Returns whether there was
    /// one to copy, so the caller knows whether the key was the prompt's.
    pub(crate) fn copy_input_selection(&mut self) -> bool {
        match self.input_area().selected_text() {
            Some(text) => {
                self.copy_text(&text);
                true
            }
            None => false,
        }
    }

    /// The transcript cell under screen position (`column`, `row`), clamped
    /// into the transcript.
    pub(crate) fn cell_at(&self, column: u16, row: u16) -> select::Cell {
        let area = self.transcript_area;
        let row = row.clamp(area.y, (area.y + area.height).saturating_sub(1));
        let col = column
            .saturating_sub(area.x)
            .min(area.width.saturating_sub(2));
        select::Cell {
            line: self.top + (row - area.y) as usize,
            col: col as usize,
        }
    }

    /// The link under transcript cell `cell`, with the regions to light: one
    /// a block marks up (an answer's `[text](href)`, a tool call's path or
    /// URL), else a web address or an existing path written out on the row.
    pub(crate) fn link_under(
        &self,
        cell: select::Cell,
    ) -> Option<(LinkTarget, Vec<transcript::LinkRegion>)> {
        if let Some((href, regions)) = self.transcript.link_at(cell.line, cell.col) {
            return Some((LinkTarget::from_href(&href, &self.cwd)?, regions));
        }
        let line = self.transcript.rendered().get(cell.line)?;
        let (cols, target) = select::link_at(line, cell.col, &self.cwd)?;
        Some((target, vec![(cell.line, cols.start, cols.end)]))
    }

    /// Light the link under the pointer while `Ctrl` is held, as the terminal
    /// panel does; whether what is lit changed.
    fn hover_link(&mut self, event: MouseEvent) -> bool {
        let area = self.transcript_area;
        let inside = event.column >= area.x
            && event.column < area.x + area.width
            && event.row >= area.y
            && event.row < area.y + area.height;
        let lit =
            (event.modifiers.contains(KeyModifiers::CONTROL) && inside && self.pending.is_none())
                .then(|| self.link_under(self.cell_at(event.column, event.row)))
                .flatten()
                .map(|(_, regions)| regions);
        if lit == self.hovered_link {
            return false;
        }
        self.hovered_link = lit;
        true
    }

    /// A click on transcript line `line`: focus the chat and select the block
    /// there; a second click on the block already selected folds/unfolds it.
    pub(crate) fn click_line(&mut self, line: usize) -> Vec<PanelEvent> {
        // A pause's ticking line resumes the run.
        if self.paused && self.pause_start.is_some() && self.transcript.is_live_pause_line(line) {
            self.resume();
            return vec![PanelEvent::NeedsRedraw];
        }
        // A click on a run's closing line selects the block above it.
        let Some(index) = self
            .transcript
            .item_at_line(line)
            .and_then(|index| self.transcript.selectable_near(index))
        else {
            return vec![PanelEvent::NeedsRedraw];
        };
        if self.chat_focus && self.selected == index {
            self.transcript.toggle_expanded(index);
        } else {
            self.chat_focus = true;
            self.selected = index;
        }
        vec![PanelEvent::NeedsRedraw]
    }

    /// Copy the text selected in the transcript with the mouse. Returns
    /// whether there was any.
    pub(crate) fn copy_text_selection(&mut self) -> bool {
        let Some(selection) = self.text_selection else {
            return false;
        };
        let width = self.transcript_area.width.saturating_sub(1).max(1) as usize;
        let text = selection.text(&self.shown_rows(), self.transcript.rendered_copy(), width);
        if text.trim().is_empty() {
            return false;
        }
        self.copy_text(&text);
        true
    }

    /// Copy the prompt's selection and delete it.
    pub(crate) fn cut_input_selection(&mut self) -> bool {
        match self.input_area().selected_text() {
            Some(text) => {
                self.copy_text(&text);
                self.input_area_mut().delete_selection();
                true
            }
            None => false,
        }
    }

    /// A paste, copy or cut while an answer to a question is being typed:
    /// it is the answer's, not the prompt's. `None` when no answer is typed or
    /// the command is no clipboard one.
    pub(crate) fn answer_clipboard(
        &mut self,
        cmd: &termide_core::PanelCommand<'_>,
    ) -> Option<termide_core::CommandResult> {
        use termide_core::{CommandResult, PanelCommand};
        let form = self
            .pending
            .as_mut()
            .map(|pending| pending.form_mut())
            .filter(|form| form.is_typing())?;
        let done = match cmd {
            PanelCommand::Paste => {
                termide_ui::clipboard::paste_text_or_paths().is_some_and(|text| form.paste(&text))
            }
            PanelCommand::PasteText { text } => form.paste(text),
            PanelCommand::Copy | PanelCommand::Cut => {
                let text = if matches!(cmd, PanelCommand::Cut) {
                    form.cut_selection()
                } else {
                    form.selected_text()
                };
                text.map(|text| self.copy_text(&text)).is_some()
            }
            _ => return None,
        };
        Some(if done {
            CommandResult::NeedsRedraw(true)
        } else {
            CommandResult::Handled(false)
        })
    }

    /// Paste the clipboard into the prompt; a large paste is held as a
    /// placeholder rather than flooding the input.
    pub(crate) fn paste_clipboard(&mut self) -> bool {
        use termide_ui::clipboard;
        // Files copied in a file manager: pictures among them are attached
        // by `paste`, which their paths reach as text. Checked before the
        // text flavor, which for a Finder copy is only the file name.
        if let Some(files) = clipboard::paste_files() {
            self.paste(&clipboard::paths_to_text(&files));
            return true;
        }
        if let Some(text) = clipboard::paste().filter(|text| !text.is_empty()) {
            self.paste(&text);
            return true;
        }
        // A bitmap with no text: a screenshot, an image copied in a browser.
        match clipboard::paste_picture() {
            Some(picture) => {
                self.attach_picture(picture);
                true
            }
            None => false,
        }
    }

    /// Put `text` on the clipboard, telling the user when the clipboard refused.
    pub(crate) fn copy_text(&mut self, text: &str) {
        if let Err(error) = termide_ui::clipboard::copy(text) {
            log::warn!("agent copy failed: {error}");
            self.notice(
                termide_i18n::t().agent_notice_clipboard_failed(),
                NoticeKind::Warn,
            );
        }
    }

    /// Splice every held paste's full content back in place of its placeholder.
    pub(crate) fn expand_pastes(&self, text: &str) -> String {
        let mut out = text.to_string();
        for paste in self.pastes.iter().filter(|paste| paste.picture.is_none()) {
            out = out.replace(&paste.placeholder, &paste.text);
        }
        out
    }

    /// Earlier requests of this session, oldest first, repeats collapsed. In
    /// shell mode these are the commands the user ran by hand, and otherwise
    /// the messages they sent: each mode walks its own history, so recalling
    /// never switches the mode under the arrows.
    pub(crate) fn history(&self) -> Vec<String> {
        let mut history: Vec<String> = Vec::new();
        for item in self.transcript.items() {
            let typed = match item {
                Item::User { text, command, .. } if !self.shell_mode => {
                    command.as_ref().unwrap_or(text).clone()
                }
                Item::Tool { call, .. } if self.shell_mode && transcript::is_user_command(call) => {
                    match call.arguments.get("command").and_then(|v| v.as_str()) {
                        Some(command) => command.to_string(),
                        None => continue,
                    }
                }
                _ => continue,
            };
            if history.last() != Some(&typed) {
                history.push(typed);
            }
        }
        history
    }

    /// Take the messages still waiting in the queue back into the input, to
    /// edit them before they go: ahead of what is typed, as they were sent
    /// first. Returns whether there were any, so `↑` walks history only once
    /// the queue is empty.
    pub(crate) fn unqueue(&mut self) -> bool {
        if self.history_pos.is_some() || self.queued_texts.is_empty() {
            return false;
        }
        self.take_back_queued()
    }

    /// The agent stopped for good: nothing will take the messages waiting
    /// for it, and its restart drops them. They go back into the input, as
    /// [`Self::unqueue`] puts them, and a notice says so; nothing is sent
    /// again unasked.
    pub(crate) fn return_queued(&mut self) {
        // What the input shows counts as typed, as at a stop.
        self.history_pos = None;
        if self.take_back_queued() {
            self.notice(
                termide_i18n::t().agent_notice_queue_returned(),
                NoticeKind::Warn,
            );
        }
    }

    /// [`Self::unqueue`]'s work: take the runtime's queue into the input.
    fn take_back_queued(&mut self) -> bool {
        // Another agent's message is not the user's to edit: in the input it
        // would go out as their words, so it goes back to wait its turn.
        let (taken, agents): (Vec<_>, Vec<_>) = self
            .runtime
            .take_queued()
            .into_iter()
            .partition(|message| message.origin.is_none());
        for message in agents {
            self.runtime.steer(message);
        }
        // What the agent already holds stays in the strip: it was sent
        // first, so it leads.
        let lens = self.runtime.queue_lens();
        self.queued_texts.truncate(lens.0);
        self.set_queued(lens);
        let Some(queued) = UserMessage::merge(taken) else {
            return false;
        };
        let typed = self.input_text();
        let text = if typed.trim().is_empty() {
            queued.typed()
        } else {
            format!("{}\n\n{typed}", queued.typed())
        };
        self.set_input(&text);
        self.hold_queued_pictures(&queued);
        true
    }

    /// Hold the pictures of `queued`, just taken back into the input, again:
    /// each under the placeholder it was pasted with when that is still in
    /// the text, in order, else under a new one put at the end.
    fn hold_queued_pictures(&mut self, queued: &UserMessage) {
        let t = termide_i18n::t();
        let mut from = 0;
        for (media_type, data) in queued.images() {
            let Some(picture) = termide_ui::clipboard::picture_from_data(media_type, data) else {
                continue;
            };
            let label = t.agent_paste_image_fmt(picture.width, picture.height);
            let text = self.input_text();
            // The earliest placeholder for a picture of this size past the
            // one the previous picture took.
            let found = (1..=self.paste_seq.max(64))
                .filter_map(|n| {
                    let placeholder = t.agent_paste_placeholder_fmt(n, &label);
                    let at = from + text.get(from..)?.find(&placeholder)?;
                    Some((at, n, placeholder))
                })
                .min_by_key(|(at, ..)| *at);
            match found {
                Some((at, n, placeholder)) => {
                    from = at + placeholder.len();
                    self.paste_seq = self.paste_seq.max(n);
                    self.pastes.push(Paste {
                        placeholder,
                        text: String::new(),
                        picture: Some(picture),
                    });
                }
                None => {
                    self.input_area_mut().move_to_end();
                    self.attach_picture(picture);
                    from = self.input_text().len();
                }
            }
        }
    }

    /// Show an earlier (`older`) or later request in the input, the way a
    /// shell recalls its history; past the newest, the draft comes back.
    /// Returns `false` with nothing further to show.
    ///
    /// The cursor lands on the edge the arrow came in through, so the next
    /// press of the same arrow moves on through history at once instead of
    /// first walking every row of a long recalled request: at the start going
    /// back, at the end going forward.
    pub(crate) fn recall(&mut self, older: bool) -> bool {
        let history = self.history();
        let next = match (self.history_pos, older) {
            (None, true) if !history.is_empty() => {
                self.draft = self.input_text();
                Some(history.len() - 1)
            }
            (None, _) | (Some(0), true) => return false,
            (Some(pos), true) => Some(pos - 1),
            (Some(pos), false) if pos + 1 < history.len() => Some(pos + 1),
            (Some(_), false) => None,
        };
        self.history_pos = next;
        let text = match next {
            Some(pos) => history[pos].clone(),
            None => std::mem::take(&mut self.draft),
        };
        self.set_input(&text);
        if older {
            self.input_area_mut().move_to_start();
        }
        true
    }

    /// Replace the input with `text`, cursor at its end.
    pub(crate) fn set_input(&mut self, text: &str) {
        self.input.set_field_text(0, text);
        self.input_area_mut().move_to_end();
    }

    /// Recompute the `/command` popup after the input changed: it shows
    /// while the input is a single `/word` with no space yet.
    /// The plain text of the block under the chat cursor, for `Copy`, trimmed of
    /// the stray leading/trailing blank lines models and tools produce.
    pub(crate) fn selected_block_text(&self) -> Option<String> {
        let text = match self.transcript.items().get(self.selected)? {
            Item::User { text, .. }
            | Item::Assistant { text, .. }
            | Item::Thinking { text, .. }
            | Item::System { text } => text.clone(),
            Item::Notice { text, .. } => text.clone(),
            Item::RunEnd { elapsed_ms, at, .. } => transcript::run_end_text(*elapsed_ms, at),
            Item::Tool {
                result, live, call, ..
            } => result
                .as_ref()
                .map(ToolResultMessage::plain_text)
                .or_else(|| live.clone())
                .unwrap_or_else(|| call.name.clone()),
        };
        Some(text.trim().to_string())
    }

    /// Open the selected block's full output as a read-only panel, for a
    /// bigger view than the inline preview. A tool with a saved raw log opens
    /// that file; anything else is written to a temporary file first. Focus
    /// stays in the chat.
    pub(crate) fn open_selected_in_panel(&mut self) -> Vec<PanelEvent> {
        // A block with pictures opens its first one.
        if self.transcript.picture(self.selected, 0).is_some() {
            return self.open_picture(self.selected, 0, false);
        }
        let Some(item) = self.transcript.items().get(self.selected) else {
            return vec![];
        };
        let (content, name) = match item {
            Item::Tool {
                call, result, live, ..
            } => {
                // A delegated task still running — the call waiting for it,
                // or handed over in the background — is followed in a panel
                // of its own, or the panel running it comes forward.
                if crate::transcript::is_delegation(call)
                    && (result.is_none() || crate::live::is_running(self.panel_id, &call.id))
                {
                    return vec![PanelEvent::FocusDelegate {
                        panel: self.panel_id,
                        call: call.id.clone(),
                    }];
                }
                // Left unfinished, it is shown as its row shows it.
                if let Some(delegate) = self
                    .restored_delegates
                    .iter()
                    .find(|delegate| delegate.call == call.id)
                {
                    return vec![PanelEvent::ViewUnfinishedDelegate {
                        panel: self.panel_id,
                        delegate: delegate.restart(),
                    }];
                }
                // A delegated task's block opens the delegate's session.
                if let Some(path) = result.as_ref().and_then(delegate_session) {
                    if path.exists() {
                        return vec![PanelEvent::OpenAgentSession(path)];
                    }
                }
                // A file it wrote that has a viewer of its own opens there.
                if let Some(target) = transcript::artifact_path(item)
                    .and_then(|href| LinkTarget::from_href(&href, &self.cwd))
                {
                    return vec![PanelEvent::OpenLink(target)];
                }
                if let Some(path) = result.as_ref().and_then(full_log_path) {
                    if path.exists() {
                        return vec![PanelEvent::ViewFile(path)];
                    }
                }
                let body = result
                    .as_ref()
                    .map(ToolResultMessage::plain_text)
                    .or_else(|| live.clone())
                    .unwrap_or_default();
                (body, format!("{}-output.txt", call.name))
            }
            Item::Assistant { text, .. } => (text.clone(), "agent-answer.md".to_string()),
            Item::Thinking { text, .. } => (text.clone(), "agent-thinking.md".to_string()),
            Item::System { text } => (text.clone(), "system-prompt.md".to_string()),
            Item::User { text, .. } => (text.clone(), "message.txt".to_string()),
            Item::Notice { .. } | Item::RunEnd { .. } => return vec![PanelEvent::NeedsRedraw],
        };
        if content.trim().is_empty() {
            self.notice(
                termide_i18n::t().agent_notice_nothing_to_open(),
                NoticeKind::Info,
            );
            return vec![PanelEvent::NeedsRedraw];
        }
        let safe: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let written = termide_fsutil::private_temp_dir("blocks").and_then(|dir| {
            let bytes = content.as_bytes();
            write_content_file(&dir, &format!("{}-{safe}", content_digest(bytes)), bytes)
        });
        match written {
            Ok(path) => vec![PanelEvent::ViewFile(path), PanelEvent::NeedsRedraw],
            Err(error) => {
                self.notice(
                    termide_i18n::t().agent_notice_cannot_open_block_fmt(&error.to_string()),
                    NoticeKind::Error,
                );
                vec![PanelEvent::NeedsRedraw]
            }
        }
    }

    /// Open the selected block's file outside termide, in the system's
    /// default application: its first picture, or the page it wrote.
    pub(crate) fn open_selected_outside(&mut self) -> Vec<PanelEvent> {
        if self.transcript.picture(self.selected, 0).is_some() {
            return self.open_picture(self.selected, 0, true);
        }
        if let Some(target) = self
            .transcript
            .items()
            .get(self.selected)
            .and_then(transcript::artifact_path)
            .and_then(|href| LinkTarget::from_href(&href, &self.cwd))
        {
            return vec![PanelEvent::OpenLinkExternal(target)];
        }
        self.notice(
            termide_i18n::t().agent_notice_nothing_to_open(),
            NoticeKind::Info,
        );
        vec![PanelEvent::NeedsRedraw]
    }

    /// Open picture `ordinal` of item `item` in the image panel, or with
    /// `outside` in the system's default application.
    pub(crate) fn open_picture(
        &mut self,
        item: usize,
        ordinal: usize,
        outside: bool,
    ) -> Vec<PanelEvent> {
        match self.picture_file(item, ordinal) {
            Ok(path) => {
                let target = LinkTarget::Path(path);
                vec![if outside {
                    PanelEvent::OpenLinkExternal(target)
                } else {
                    PanelEvent::OpenLink(target)
                }]
            }
            Err(error) => {
                self.notice(
                    termide_i18n::t().agent_notice_cannot_open_block_fmt(&error.to_string()),
                    NoticeKind::Error,
                );
                vec![PanelEvent::NeedsRedraw]
            }
        }
    }

    /// A file holding picture `ordinal` of item `item`: the image `read`
    /// returned it from while that is still there, or else its data written
    /// to a temporary file ([`write_picture`]).
    fn picture_file(&self, item: usize, ordinal: usize) -> std::io::Result<std::path::PathBuf> {
        let (_, data) = self
            .transcript
            .picture(item, ordinal)
            .ok_or(std::io::ErrorKind::NotFound)?;
        if let Some(Item::Tool { call, .. }) = self.transcript.items().get(item) {
            let source = (call.name == "read" && ordinal == 0)
                .then(|| call.arguments.get("path")?.as_str())
                .flatten()
                .filter(|href| termide_ui::text_utils::is_image_path(href))
                .and_then(|href| LinkTarget::from_href(href, &self.cwd));
            if let Some(LinkTarget::Path(path)) = source {
                if path.is_file() {
                    return Ok(path);
                }
            }
        }
        let bytes = termide_panel_image::inline::picture_bytes(data)
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidData))?;
        write_picture(&termide_fsutil::private_temp_dir("pictures")?, &bytes)
    }

    /// The `@`-file mention under the cursor: the span from the `@` to the
    /// cursor and the text typed after it. `@` counts only at the start of a
    /// word (line start or after whitespace), and the mention ends at the
    /// first space, so it is one path.
    pub(crate) fn mention_at_cursor(&self) -> Option<(MentionSpan, String)> {
        let cursor = self.input_area().cursor();
        let chars: Vec<char> = self.input_area().lines().get(cursor.row)?.chars().collect();
        if cursor.col > chars.len() {
            return None;
        }
        let mut i = cursor.col;
        while i > 0 {
            let c = chars[i - 1];
            if c == '@' {
                let starts_word = i == 1 || chars[i - 2].is_whitespace();
                if !starts_word {
                    return None;
                }
                let prefix: String = chars[i..cursor.col].iter().collect();
                return Some((
                    MentionSpan {
                        row: cursor.row,
                        start: i - 1,
                        end: cursor.col,
                    },
                    prefix,
                ));
            }
            if c.is_whitespace() {
                return None;
            }
            i -= 1;
        }
        None
    }

    /// Whether a built-in command applies now, see [`Offer`].
    pub(crate) fn offers(&self, offer: Offer) -> bool {
        match offer {
            Offer::Always => true,
            Offer::Native => !self.external,
            Offer::WithSessions => self.session_dir.is_some(),
            Offer::Pausable => self.is_busy() && self.runtime.capabilities().can_pause,
            Offer::Continuable => {
                self.paused
                    || self.pause_requested
                    || (!self.is_busy() && (self.retry_wait.is_some() || self.retry_ready))
            }
        }
    }

    pub(crate) fn refresh_completion(&mut self) {
        self.completion_span = None;
        // A shell command is not a slash command or a mention: `/usr/bin` and
        // `@` there are the command's own.
        if self.shell_mode {
            self.completion = None;
            return;
        }
        let text = self.input_area().text();
        let word = text.strip_prefix('/').filter(|rest| {
            self.input_area().line_count() <= 1 && !rest.contains(char::is_whitespace)
        });
        let Some(prefix) = word else {
            return self.refresh_file_completion();
        };
        let mut items: Vec<CompletionItem> = self
            .catalog
            .prompts()
            .into_iter()
            .filter(|template| template.name.starts_with(prefix))
            .map(|template| {
                CompletionItem::new(template.name.clone())
                    .with_label(format!("/{}", template.name))
                    .with_hint(template.argument_hint)
                    .with_description(template.description)
            })
            .collect();
        let taken: Vec<String> = items.iter().map(|i| i.value.clone()).collect();
        let scripts: Vec<CommandScript> = self
            .catalog
            .commands()
            .into_iter()
            .filter(|c| c.name.starts_with(prefix) && !taken.contains(&c.name))
            .collect();
        for script in scripts {
            let description = if script.trusted {
                script.description
            } else if script.description.is_empty() {
                termide_i18n::t().agent_project_command().to_string()
            } else {
                termide_i18n::t().agent_project_command_fmt(&script.description)
            };
            items.push(
                CompletionItem::new(script.name.clone())
                    .with_label(format!("/{}", script.name))
                    .with_hint(script.argument_hint)
                    .with_description(description),
            );
        }
        // A skill whose name something else takes is offered as `skill:<name>`,
        // found by either spelling.
        // One kept to the user says so: the model never loads it itself.
        for (reach, skill) in self.slash_skills() {
            if reach.starts_with(prefix) || skill.name.starts_with(prefix) {
                let description = user_skill_description(&skill);
                items.push(
                    CompletionItem::new(reach.clone())
                        .with_label(format!("/{reach}"))
                        .with_hint(skill.argument_hint)
                        .with_description(description),
                );
            }
        }
        let t = termide_i18n::t();
        for builtin in BUILTINS.iter().filter(|b| self.offers(b.offer)) {
            if builtin.name.starts_with(prefix) {
                items.push(
                    CompletionItem::new(builtin.name)
                        .with_label(format!("/{}", builtin.name))
                        .with_hint((builtin.hint)(t))
                        .with_description((builtin.description)(t)),
                );
            }
        }
        // The external agent's own commands, but those termide's take.
        for command in self.agent_commands() {
            if command.name.starts_with(prefix) && !items.iter().any(|i| i.value == command.name) {
                items.push(
                    CompletionItem::new(command.name.clone())
                        .with_label(format!("/{}", command.name))
                        .with_hint(command.hint)
                        .with_description(command.description),
                );
            }
        }
        if items.is_empty() {
            self.completion = None;
            return;
        }
        // Prompts, command scripts and built-ins are gathered in different
        // groups; show the whole `/` list in one alphabetical order.
        items.sort_by(|a, b| a.value.cmp(&b.value));
        match &mut self.completion {
            Some(list) => list.set_items(items),
            None => self.completion = Some(CompletionList::new(items)),
        }
    }

    /// The `@`-file popup: files and directories under the panel's directory
    /// matching the text after `@`, so a path is a few keystrokes and a
    /// selection. A directory ends with `/` and reopens the popup for its
    /// contents; a file inserts the path and a space. Reuses the same
    /// completion widget as `/`.
    pub(crate) fn refresh_file_completion(&mut self) {
        let Some((span, prefix)) = self.mention_at_cursor() else {
            self.completion = None;
            return;
        };
        let mut items = snippet_completions(&prefix);
        items.extend(file_completions(&self.cwd, &prefix));
        if items.is_empty() {
            self.completion = None;
            return;
        }
        self.completion_span = Some(span);
        match &mut self.completion {
            Some(list) => list.set_items(items),
            None => self.completion = Some(CompletionList::new(items)),
        }
    }

    /// Put the highlighted completion into the input. A `/`-command replaces
    /// the whole input; an `@`-file mention replaces just its span, and
    /// `@selection` or `@term` gives way to the text it names, which the app
    /// fetches and hands back through [`AgentPanel::attach_snippet`].
    pub(crate) fn accept_completion(&mut self) -> Vec<PanelEvent> {
        let redraw = vec![PanelEvent::NeedsRedraw];
        let Some(list) = self.completion.take() else {
            return redraw;
        };
        let Some(item) = list.selected_item().cloned() else {
            return redraw;
        };
        if let (Some(span), Some(wanted)) = (self.completion_span, snippet_wanted(&item.value)) {
            self.completion_span = None;
            self.input_area_mut().set_cursor(span.row, span.end);
            for _ in span.start..span.end {
                self.input_area_mut().backspace();
            }
            return vec![
                PanelEvent::WantSnippet {
                    panel: self.panel_id(),
                    wanted,
                },
                PanelEvent::NeedsRedraw,
            ];
        }
        match self.completion_span.take() {
            None => {
                let text = format!("/{} ", item.value);
                self.set_input(&text);
            }
            Some(span) => {
                let is_dir = item.value.ends_with('/');
                // Delete the `@`+prefix typed so far.
                self.input_area_mut().set_cursor(span.row, span.end);
                for _ in span.start..span.end {
                    self.input_area_mut().backspace();
                }
                if is_dir {
                    // Keep the `@` so the popup reopens for the directory's
                    // contents and the user can drill in.
                    self.input_area_mut().insert('@');
                    self.input_area_mut().insert_str(&item.value);
                    self.refresh_completion();
                } else {
                    // A chosen file becomes a plain path the agent can read.
                    self.input_area_mut().insert_str(&item.value);
                    self.input_area_mut().insert(' ');
                }
            }
        }
        redraw
    }

    /// The input changed by typing: history browsing ends, the popup follows.
    pub(crate) fn after_edit(&mut self) {
        self.show_prompt();
        // Typing into the prompt lets the transcript's selection go, as
        // typing does in the terminal panel.
        self.text_selection = None;
        self.history_pos = None;
        self.refresh_completion();
    }

    pub(crate) fn viewport_height(&self) -> usize {
        self.transcript_area.height as usize
    }

    pub(crate) fn max_top(&self) -> usize {
        self.transcript
            .line_count()
            .saturating_sub(self.viewport_height())
    }

    pub(crate) fn scroll_by(&mut self, delta: i32) {
        // The welcome banner scrolls as its own document, the list's cursor
        // left where it is, as a selected block is by the transcript's wheel.
        if self.banner_shown() {
            self.banner_top = self
                .banner_top
                .saturating_add_signed(delta as isize)
                .min(self.banner_max_top());
            return;
        }
        let max_top = self.max_top();
        let next = if delta < 0 {
            self.top.saturating_sub(delta.unsigned_abs() as usize)
        } else {
            self.top.saturating_add(delta as usize)
        };
        self.top = next.min(max_top);
        self.follow = self.top >= max_top;
    }

    /// Unfold every block, or fold them all back when any is unfolded, and
    /// have fresh blocks do the same: unfolded they arrive in full, folded
    /// they follow the configured mode (on finish, when that is `never`).
    pub(crate) fn toggle_all_folded(&mut self) {
        let expand = !self.transcript.any_expanded();
        self.fold = match (expand, self.fold_setting) {
            (true, _) => FoldMode::Never,
            (false, FoldMode::Never) => FoldMode::OnFinish,
            (false, setting) => setting,
        };
        self.transcript.set_fold(self.fold);
        self.transcript.set_all_expanded(expand);
    }

    /// Bring the selected block into view after the selection moves. Scrolling
    /// is otherwise free, so this runs only from block navigation, not on every
    /// frame — a block scrolled off screen stays off until the selection moves.
    /// Uses the geometry of the last render (viewport height, flat-line layout).
    pub(crate) fn scroll_selected_into_view(&mut self) {
        let height = self.viewport_height();
        if height == 0 {
            return;
        }
        let Some(first) = self.transcript.first_line_of(self.selected) else {
            return;
        };
        let mut last = first;
        while self.transcript.item_at_line(last + 1) == Some(self.selected) {
            last += 1;
        }
        if first < self.top {
            // The block starts above the viewport: show it from its start.
            self.top = first;
        } else if last >= self.top + height {
            // It ends below the viewport: reveal its end, or, when it is taller
            // than the viewport, its start so it reads from the top.
            self.top = if last - first < height {
                last + 1 - height
            } else {
                first
            };
        }
        self.top = self.top.min(self.max_top());
        self.follow = self.top >= self.max_top();
    }

    /// The body of [`Panel::handle_key`].
    /// A key while the panel follows another agent's task: `Ctrl+T` takes
    /// the task over, `Esc` stops it; scrolling, the chat's blocks, copying,
    /// the summary and saving the chat go on as usual (`None`). Anything
    /// else — typing, the session's keys, the mode — takes nothing.
    fn delegate_key(&mut self, key: KeyEvent) -> Option<Vec<PanelEvent>> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let passes = match key.code {
            KeyCode::Char('t') if ctrl && !alt => return Some(self.ask_take_over()),
            // Esc only steps away: back to the panel that delegated the task.
            KeyCode::Esc => return Some(self.leave_watched()),
            KeyCode::F(5) if self.in_overlay => return Some(self.carry_on_watched()),
            KeyCode::F(9) if self.in_overlay => return Some(vec![PanelEvent::DockOverlay]),
            KeyCode::Char('s' | 'c' | 'o') if ctrl && !alt => true,
            KeyCode::F(3) => true,
            KeyCode::F(_) => false,
            _ if self.chat_focus => true,
            KeyCode::Tab | KeyCode::PageUp | KeyCode::PageDown => true,
            KeyCode::Up | KeyCode::Down | KeyCode::Home | KeyCode::End => ctrl,
            _ => false,
        };
        (!passes).then(Vec::new)
    }

    pub(crate) fn on_key(&mut self, chord: KeyChord) -> Vec<PanelEvent> {
        // A shortcut — a Ctrl/Alt chord, or any key while the chat has focus
        // and nothing is being typed — matches on the canonical form, so it
        // works on a non-Latin layout too (`Ctrl+щ` is `Ctrl+O`). Typing into
        // the input or a pending question keeps the raw key.
        let raw = chord.raw;
        let shortcut = raw
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            || (self.chat_focus && self.pending.is_none());
        let key = if shortcut { chord.canonical } else { raw };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let page = (self.viewport_height() as i32 - 1).max(1);

        // The find bar comes before a question asked meanwhile: what is
        // typed in it must not answer one.
        if let Some(events) = self.find_key(chord) {
            return events;
        }

        // A pending question takes the keys first: the arrows, Enter, a
        // digit or Esc answer it; only scrolling passes by.
        if let Some(pending) = &mut self.pending {
            // A typed answer takes its editing chords (`Ctrl+arrows`,
            // `Ctrl+A`, `Ctrl+Z`) as any field does.
            let typing = pending.form().is_typing();
            let action = if alt || (ctrl && !typing) {
                ChoiceAction::NotHandled
            } else {
                pending.form_mut().handle_key(key)
            };
            let scroll_key = matches!(key.code, KeyCode::PageUp | KeyCode::PageDown)
                || (ctrl
                    && matches!(
                        key.code,
                        KeyCode::Up
                            | KeyCode::Down
                            | KeyCode::Home
                            | KeyCode::End
                            | KeyCode::Char('o')
                    ));
            if self.apply_form_action(action.clone()) {
                return vec![PanelEvent::NeedsRedraw];
            }
            if action == ChoiceAction::NotHandled && !scroll_key {
                return vec![];
            }
        }

        // The rewind list takes the keys next; one it has no use for closes
        // it and goes on.
        if let Some(events) = self.rewind_picker_key(key) {
            return events;
        }

        // While another agent's task runs here, the input and the keys that
        // act on the session take nothing; see `delegate_key`.
        if self.is_delegate() {
            if let Some(events) = self.delegate_key(key) {
                return events;
            }
        }

        // Ctrl+S saves the chat as Markdown, wherever the focus sits in the
        // panel — the same as the `[≡]` menu's entry.
        if ctrl && !alt && !shift && key.code == KeyCode::Char('s') {
            return self.save_chat();
        }
        // F2 renames the session, wherever the focus sits in the panel — the
        // same prompt as the `[≡]` menu's Rename. In the banner's list of
        // recent sessions it renames the one under the cursor instead.
        if key.code == KeyCode::F(2) && !ctrl && !alt && !shift {
            if self.recent_list_targeted() {
                return self.ask_rename_recent_session();
            }
            return self.handle_status_action(RENAME_ACTION);
        }
        // F3 shows a summary of the session, F4 offers a message to rewind to.
        if key.code == KeyCode::F(3) && !ctrl && !alt && !shift {
            return self.session_summary();
        }
        if key.code == KeyCode::F(4) && !ctrl && !alt && !shift {
            return self.ask_rewind();
        }
        // F5 forks the session: the log is copied and the copy opens in a new
        // panel, while this one goes on with its own.
        if key.code == KeyCode::F(5) && !ctrl && !alt && !shift {
            return self.ask_fork_session(None);
        }
        // F6 switches session (the picker), F7 starts a new one, F8 deletes the
        // current one behind a confirmation card.
        if key.code == KeyCode::F(6) && !ctrl && !alt && !shift {
            return self.handle_status_action(RESUME_ACTION);
        }
        if key.code == KeyCode::F(7) && !ctrl && !alt && !shift {
            return self.handle_status_action(NEW_SESSION_ACTION);
        }
        // In the banner's list of recent sessions F8 deletes the one under the
        // cursor instead: the fresh session itself has nothing to delete.
        if key.code == KeyCode::F(8) && !ctrl && !alt && !shift {
            if self.recent_list_targeted() {
                return self.ask_delete_recent_session();
            }
            return self.ask_delete_session();
        }
        // With no conversation to search yet (see `find_key`), Ctrl+F
        // searches the banner's list of sessions by title, the prompt
        // box taking the query; in a search it brings the keyboard back to
        // the query.
        if ctrl && !alt && !shift && key.code == KeyCode::Char('f') {
            if self.session_search_on() {
                self.chat_focus = false;
            } else if !self.start_session_search() {
                return vec![];
            }
            return vec![PanelEvent::NeedsRedraw];
        }

        // The completion list gets the navigation keys while it is open, except
        // the `Shift`-held ones: those extend the prompt's selection.
        let selecting = shift
            && matches!(
                key.code,
                KeyCode::Up
                    | KeyCode::Down
                    | KeyCode::Left
                    | KeyCode::Right
                    | KeyCode::Home
                    | KeyCode::End
            );
        let completion_action = match &mut self.completion {
            Some(list) if !ctrl && !alt && !selecting => list.handle_key(key),
            _ => CompletionAction::NotHandled,
        };
        match completion_action {
            CompletionAction::Handled => return vec![PanelEvent::NeedsRedraw],
            CompletionAction::Dismiss => {
                self.completion = None;
                return vec![PanelEvent::NeedsRedraw];
            }
            CompletionAction::Accept => {
                // Enter on the command already typed in full sends it; on a
                // partial one, or on Tab, it completes, like a shell.
                let typed = self.input_area().text();
                let exact = self.completion_span.is_none()
                    && key.code == KeyCode::Enter
                    && self
                        .completion
                        .as_ref()
                        .and_then(CompletionList::selected_item)
                        .is_some_and(|item| format!("/{}", item.value) == typed.trim());
                if exact {
                    return self.submit();
                }
                return self.accept_completion();
            }
            CompletionAction::NotHandled => {}
        }

        // Chat focus: the arrows walk the blocks, Space/Enter fold the one
        // under the cursor and ←/→ fold or unfold it as in the file manager's
        // tree, Tab or Esc hands focus back to the input.
        // On the welcome banner the chat focus walks its recent sessions
        // instead: the arrows, the page keys and Home/End move the cursor,
        // Enter opens the session under it and Delete (like F8) deletes it.
        // A printable character the chat has no use for means the user meant
        // to type: focus goes back to the prompt and the key lands there, so a
        // forgotten Tab costs nothing. The raw key is replayed, keeping the
        // layout's character rather than its Latin canonical form.
        let typed = |code: KeyCode| matches!(code, KeyCode::Char(_)) && !ctrl && !alt;
        if self.chat_focus && self.recent_list_shown() {
            let page = self.viewport_height().max(1) as isize;
            match key.code {
                KeyCode::Delete => return self.ask_delete_recent_session(),
                KeyCode::Esc if self.session_search_on() => self.end_session_search(),
                KeyCode::Tab | KeyCode::Esc => self.chat_focus = false,
                KeyCode::Up if !ctrl => self.move_recent_selection(-1),
                KeyCode::Down if !ctrl => self.move_recent_selection(1),
                KeyCode::PageUp => self.move_recent_selection(-page),
                KeyCode::PageDown => self.move_recent_selection(page),
                KeyCode::Home => self.move_recent_selection(isize::MIN),
                KeyCode::End => self.move_recent_selection(isize::MAX),
                KeyCode::Enter => {
                    self.open_recent_session(self.recent.selected());
                }
                code if typed(code) => {
                    self.chat_focus = false;
                    return self.on_key(chord);
                }
                _ => return vec![],
            }
            return vec![PanelEvent::NeedsRedraw];
        }
        // The session search's query has the keyboard.
        if self.session_search_on() {
            self.chat_focus = false;
            return self.search_key(key);
        }
        if self.chat_focus {
            let count = self.transcript.items().len();
            match key.code {
                KeyCode::Tab | KeyCode::Esc => {
                    self.chat_focus = false;
                    return vec![PanelEvent::NeedsRedraw];
                }
                KeyCode::Up if !ctrl => {
                    if let Some(prev) = (0..self.selected)
                        .rev()
                        .find(|&i| self.transcript.is_selectable(i))
                    {
                        self.selected = prev;
                    }
                    self.follow = false;
                    self.scroll_selected_into_view();
                    return vec![PanelEvent::NeedsRedraw];
                }
                KeyCode::Down if !ctrl => {
                    if let Some(next) =
                        (self.selected + 1..count).find(|&i| self.transcript.is_selectable(i))
                    {
                        self.selected = next;
                    }
                    self.follow = false;
                    self.scroll_selected_into_view();
                    return vec![PanelEvent::NeedsRedraw];
                }
                KeyCode::Char(' ') | KeyCode::Enter => {
                    self.transcript.toggle_expanded(self.selected);
                    return vec![PanelEvent::NeedsRedraw];
                }
                // Shift+←/→ pan the block's diagram too wide for the panel.
                KeyCode::Left | KeyCode::Right if shift && !ctrl && !alt => {
                    let Some(spot) = self.selected_wide_diagram() else {
                        return vec![];
                    };
                    let step = pan::KEY_STEP as isize;
                    let delta = if key.code == KeyCode::Right {
                        step
                    } else {
                        -step
                    };
                    return self.pan_diagram(&spot, delta);
                }
                KeyCode::Left | KeyCode::Right if !ctrl && !alt && !shift => {
                    let expand = key.code == KeyCode::Right;
                    if !self.transcript.set_expanded(self.selected, expand) {
                        return vec![];
                    }
                    return vec![PanelEvent::NeedsRedraw];
                }
                // `O` opens it outside; a terminal may report it as `Shift+o`.
                KeyCode::Char('O') if !ctrl && !alt => {
                    return self.open_selected_outside();
                }
                KeyCode::Char('o') if shift && !ctrl && !alt => {
                    return self.open_selected_outside();
                }
                KeyCode::Char('o') if !ctrl => {
                    return self.open_selected_in_panel();
                }
                KeyCode::Char('o') if ctrl => {
                    self.toggle_all_folded();
                    return vec![PanelEvent::NeedsRedraw];
                }
                KeyCode::PageUp => {
                    self.scroll_by(-page);
                    return vec![PanelEvent::NeedsRedraw];
                }
                KeyCode::PageDown => {
                    self.scroll_by(page);
                    return vec![PanelEvent::NeedsRedraw];
                }
                code if typed(code) => {
                    self.show_prompt();
                    self.chat_focus = false;
                    return self.on_key(chord);
                }
                // Everything else is swallowed so it does not reach the
                // (unfocused) input.
                _ => return vec![],
            }
        }
        // From the input, Tab moves focus into the chat when it has a block
        // (annotations alone give the cursor nowhere to stop).
        let last_block = self
            .transcript
            .items()
            .len()
            .checked_sub(1)
            .and_then(|last| self.transcript.selectable_near(last));
        // Under the banner the notices are not blocks to walk.
        let last_block = last_block.filter(|_| !self.banner_shown());
        if let (KeyCode::Tab, Some(last_block)) = (key.code, last_block) {
            self.chat_focus = true;
            self.follow = false;
            self.selected = last_block;
            return vec![PanelEvent::NeedsRedraw];
        }
        // With no conversation yet, Tab moves focus into the banner's list of
        // recent sessions, when it has one.
        if key.code == KeyCode::Tab && self.recent_list_shown() {
            self.chat_focus = true;
            self.scroll_recent_selection_into_view();
            return vec![PanelEvent::NeedsRedraw];
        }

        match key.code {
            KeyCode::Esc => {
                // A command the user ran by hand stops first: it is theirs and
                // in the way, and stopping it should not also abort a run.
                if self.cancel_user_command() {
                    return vec![PanelEvent::NeedsRedraw];
                }
                // Then shell mode ends, with whatever command was being typed;
                // a run the agent is on goes on.
                if self.shell_mode {
                    self.shell_mode = false;
                    self.clear_input();
                    self.after_edit();
                } else if !self.input_area().is_empty() {
                    // Typed text goes first, even mid-run: the next Esc stops.
                    self.clear_input();
                    self.after_edit();
                } else if self.is_busy() {
                    self.abort();
                } else if self.goal_task.take().is_some() {
                    self.notice(
                        termide_i18n::t().agent_notice_goal_stopped(),
                        NoticeKind::Info,
                    );
                } else if self.loop_task.take().is_some() {
                    self.notice(
                        termide_i18n::t().agent_notice_loop_stopped(),
                        NoticeKind::Info,
                    );
                } else {
                    let points = self.rewind_points();
                    if points.is_empty() {
                        return vec![];
                    }
                    // With nothing left to stop or clear, Esc goes back in
                    // the conversation, as in Claude Code.
                    return self.offer_rewind(points);
                }
            }
            KeyCode::Enter if shift || alt => {
                self.input_area_mut().insert_newline();
                self.after_edit();
            }
            KeyCode::Char('j') if ctrl => {
                self.input_area_mut().insert_newline();
                self.after_edit();
            }
            KeyCode::Enter => return self.submit(),
            KeyCode::Char('o') if ctrl => self.toggle_all_folded(),
            KeyCode::BackTab if !self.external || self.runtime.capabilities().follows_mode => {
                let next = self.mode.get().next();
                return vec![self.set_mode(next), PanelEvent::NeedsRedraw];
            }
            KeyCode::PageUp => self.scroll_by(-page),
            KeyCode::PageDown => self.scroll_by(page),
            KeyCode::Home if ctrl => {
                self.top = 0;
                self.follow = false;
            }
            KeyCode::End if ctrl => self.follow = true,
            KeyCode::Up if ctrl => self.scroll_by(-1),
            KeyCode::Down if ctrl => self.scroll_by(1),
            KeyCode::Up | KeyCode::Down => {
                // Past the first or last line, `↑` first takes back what is
                // still queued, then the arrows walk through what was asked
                // before, as in a shell; with Shift held the selection takes
                // the arrow and history waits.
                let up = key.code == KeyCode::Up;
                let handled = self.input.edit_field(0, key) != FieldEdit::NotHandled
                    || shift
                    || (up && self.unqueue())
                    || self.recall(up);
                if !handled {
                    return vec![];
                }
            }
            // Prompt clipboard: the panel owns these so a large paste keeps its
            // placeholder handling and a failure can raise a notice.
            KeyCode::Char('c') if ctrl => {
                if !self.copy_input_selection() && !self.copy_text_selection() {
                    return vec![];
                }
            }
            KeyCode::Char('x') if ctrl => {
                if !self.cut_input_selection() {
                    return vec![];
                }
                self.after_edit();
            }
            KeyCode::Char('v') if ctrl => {
                if !self.paste_clipboard() {
                    return vec![];
                }
                self.after_edit();
            }
            // `$` into an empty input switches it to shell commands, and the
            // `$` itself becomes the prompt marker, as it heads a shell call's
            // block; Backspace in the empty input switches back, as Esc does.
            KeyCode::Char('$')
                if !ctrl && !alt && !self.shell_mode && self.input_area().is_empty() =>
            {
                self.shell_mode = true;
                self.after_edit();
            }
            KeyCode::Backspace if !alt && self.shell_mode && self.input_area().is_empty() => {
                self.shell_mode = false;
                self.after_edit();
            }
            // Everything the prompt edits with: typing, deletion, character and
            // word navigation and selection.
            KeyCode::Left
            | KeyCode::Right
            | KeyCode::Home
            | KeyCode::End
            | KeyCode::Backspace
            | KeyCode::Delete
            | KeyCode::Char(_)
                if !alt =>
            {
                let edit = self.input.edit_field(0, key);
                if edit == FieldEdit::NotHandled {
                    return vec![];
                }
                if edit == FieldEdit::Edited {
                    self.after_edit();
                }
            }
            _ => return vec![],
        }
        vec![PanelEvent::NeedsRedraw]
    }

    /// The body of [`Panel::handle_mouse`].
    pub(crate) fn on_mouse(&mut self, event: MouseEvent) -> Vec<PanelEvent> {
        if let Some(events) = self.find_mouse(event) {
            return events;
        }
        if matches!(event.kind, MouseEventKind::Moved) && self.hover_link(event) {
            return vec![PanelEvent::NeedsRedraw];
        }
        // The panel keeps one mouse selection: a press anywhere — the prompt,
        // an answer, a button, the transcript — lets the transcript's go, as
        // a click does in any text view. A press in the transcript may start
        // a new one below.
        let dropped = matches!(event.kind, MouseEventKind::Down(MouseButton::Left))
            && self.text_selection.take().is_some();
        // The prompt box claims its own presses and drags: a press places the
        // cursor, a drag selects the text under it. It is asked first because
        // the bar sits below the transcript, whose rows would otherwise take
        // every click, and because a release must reach the bar to end a drag
        // that started in it — even after the pointer has been dragged up into
        // the transcript. A pending question keeps its clicks to itself.
        // A run control on the prompt's border acts on the press.
        if matches!(event.kind, MouseEventKind::Down(MouseButton::Left)) {
            // The buttons under a delegate's view over the layout.
            if let Some(button) = self.view_button_at(event.column, event.row) {
                return match button {
                    ViewButton::CarryOn => self.carry_on_watched(),
                    ViewButton::Dock => vec![PanelEvent::DockOverlay],
                    ViewButton::TakeOver => self.ask_take_over(),
                    ViewButton::Stop => self.ask_stop_watched(),
                    ViewButton::Close => self.leave_watched(),
                };
            }
            let button = self
                .input
                .border_button_at(event.column, event.row)
                .and_then(|index| self.run_buttons.get(index).copied());
            if let Some(button) = button {
                // Another agent's task: nothing ends it without a yes.
                if self.is_delegate() {
                    return match button {
                        RunButton::Stop => self.ask_stop_watched(),
                        RunButton::TakeOver => self.ask_take_over(),
                        RunButton::Pause | RunButton::Continue => Vec::new(),
                    };
                }
                match button {
                    RunButton::Pause => {
                        self.request_pause();
                    }
                    RunButton::Continue if self.paused && !self.is_busy() => self.resume(),
                    RunButton::Continue if self.retry_wait.is_some() && !self.is_busy() => {
                        self.retry_now();
                    }
                    RunButton::Continue => self.cancel_pause(),
                    RunButton::Stop if self.paused && !self.is_busy() => self.stop_paused(),
                    RunButton::Stop if self.retry_wait.is_some() && !self.is_busy() => {
                        self.cancel_retry_wait()
                    }
                    RunButton::Stop => self.abort(),
                    RunButton::TakeOver => {}
                }
                return vec![PanelEvent::NeedsRedraw];
            }
        }
        // An answer being typed to a question takes its own presses and
        // drags, as the prompt does: placing the cursor, selecting.
        if let Some(pending) = &mut self.pending {
            let form = pending.form_mut();
            let (x, y) = (event.column, event.row);
            let taken = match event.kind {
                MouseEventKind::Down(MouseButton::Left) => form.mouse_press(x, y),
                MouseEventKind::Drag(MouseButton::Left) => form.mouse_drag(x, y),
                MouseEventKind::Up(MouseButton::Left) => form.mouse_release(),
                _ => false,
            };
            if taken {
                self.form_clicks.reset();
                return vec![PanelEvent::NeedsRedraw];
            }
        }
        if self.pending.is_none()
            && self.press.is_none()
            && self.find.is_none()
            && self.input.mouse_hits(event)
        {
            // While another agent's task runs here the input takes nothing and
            // names that agent instead: a click on it goes back to its panel.
            if let Some(by) = self.delegated_by() {
                return match event.kind {
                    MouseEventKind::Down(MouseButton::Left) => {
                        vec![PanelEvent::FocusAgentPanel(by)]
                    }
                    _ => vec![],
                };
            }
            self.input.handle_mouse(event);
            match event.kind {
                MouseEventKind::Up(_) => return vec![],
                _ => {
                    self.chat_focus = false;
                    return vec![PanelEvent::NeedsRedraw];
                }
            }
        }
        // A diagram too wide for the panel pans under the horizontal wheel
        // (or Shift+wheel) and by its scrollbar, whose drag holds the mouse
        // until the button is let go.
        let step = pan::WHEEL_STEP as isize;
        let shift = event.modifiers.contains(KeyModifiers::SHIFT);
        let pan = match event.kind {
            MouseEventKind::ScrollRight => Some(step),
            MouseEventKind::ScrollLeft => Some(-step),
            MouseEventKind::ScrollDown if shift => Some(step),
            MouseEventKind::ScrollUp if shift => Some(-step),
            _ => None,
        };
        if let Some(delta) = pan {
            return match self.diagram_under(event.column, event.row) {
                Some(spot) => self.pan_diagram(&spot, delta),
                None if matches!(
                    event.kind,
                    MouseEventKind::ScrollLeft | MouseEventKind::ScrollRight
                ) =>
                {
                    vec![]
                }
                None => {
                    self.scroll_by(if delta > 0 { 3 } else { -3 });
                    vec![PanelEvent::NeedsRedraw]
                }
            };
        }
        match event.kind {
            MouseEventKind::Drag(MouseButton::Left) if self.diagram_drag.is_some() => {
                return self.drag_diagram_bar(event.column).unwrap_or_default();
            }
            MouseEventKind::Up(MouseButton::Left) if self.diagram_drag.take().is_some() => {
                return vec![];
            }
            _ => {}
        }
        match event.kind {
            MouseEventKind::ScrollDown => self.scroll_by(3),
            MouseEventKind::ScrollUp => self.scroll_by(-3),
            MouseEventKind::Drag(MouseButton::Left) => {
                let Some(anchor) = self.press else {
                    return vec![];
                };
                // Dragged past an edge, the transcript scrolls under it.
                let area = self.transcript_area;
                if event.row < area.y {
                    self.scroll_by(-1);
                } else if event.row >= area.y + area.height {
                    self.scroll_by(1);
                }
                let head = self.cell_at(event.column, event.row);
                self.text_selection = Some(select::TextSelection { anchor, head });
            }
            MouseEventKind::Up(MouseButton::Left) => {
                let Some(press) = self.press.take() else {
                    return vec![];
                };
                if self.text_selection.is_some_and(|sel| !sel.is_empty()) {
                    return vec![PanelEvent::NeedsRedraw];
                }
                self.text_selection = None;
                // Ctrl+click follows a link inside, Ctrl+Alt+click opens it
                // outside, as in the terminal panel; the app opens it the
                // same way from every panel.
                // A plain click on an artifact card opens the file it names,
                // Alt+click outside.
                if !event.modifiers.contains(KeyModifiers::CONTROL) && self.pending.is_none() {
                    if let Some(target) = self
                        .transcript
                        .card_at(press.line)
                        .and_then(|href| LinkTarget::from_href(href, &self.cwd))
                    {
                        return vec![if event.modifiers.contains(KeyModifiers::ALT) {
                            PanelEvent::OpenLinkExternal(target)
                        } else {
                            PanelEvent::OpenLink(target)
                        }];
                    }
                    // A click on a picture of the block already picked opens
                    // it in the image panel, as a first click picks the block
                    // anywhere; Alt+click opens it outside at once.
                    if let Some(spot) = self.transcript.picture_at(press.line, press.col) {
                        let outside = event.modifiers.contains(KeyModifiers::ALT);
                        if outside || (self.chat_focus && self.selected == spot.item) {
                            return self.open_picture(spot.item, spot.ordinal, outside);
                        }
                    }
                }
                if event.modifiers.contains(KeyModifiers::CONTROL) {
                    if let Some((target, _)) = self.link_under(press) {
                        self.hovered_link = None;
                        return vec![if event.modifiers.contains(KeyModifiers::ALT) {
                            PanelEvent::OpenLinkExternal(target)
                        } else {
                            PanelEvent::OpenLink(target)
                        }];
                    }
                }
                return self.click_line(press.line);
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if self.pending.is_some() {
                    // A click on a row selects it, and only a second click (a
                    // double click) on the same row confirms — so a misplaced
                    // click cannot answer. A checkbox of a multi-select form
                    // toggles at once, as that answers nothing. A click on the
                    // detail folds it.
                    let form = self.pending.as_ref().expect("pending checked above").form();
                    let hit = form.hit(event.column, event.row);
                    if let Some(index) = hit {
                        let checkbox = form.is_checkbox(index);
                        if checkbox || self.form_clicks.click(index) >= 2 {
                            self.form_clicks.reset();
                            let action = self
                                .pending
                                .as_mut()
                                .expect("pending checked above")
                                .form_mut()
                                .activate_at(index);
                            if self.apply_form_action(action) {
                                return vec![PanelEvent::NeedsRedraw];
                            }
                        } else {
                            self.pending
                                .as_mut()
                                .expect("pending checked above")
                                .form_mut()
                                .select(index);
                        }
                        return vec![PanelEvent::NeedsRedraw];
                    }
                    if self
                        .pending
                        .as_mut()
                        .expect("pending checked above")
                        .form_mut()
                        .click_select(event.column, event.row)
                    {
                        self.form_clicks.reset();
                        return vec![PanelEvent::NeedsRedraw];
                    }
                }
                if let Some(list) = &mut self.completion {
                    if let Some(index) = list.hit(event.column, event.row) {
                        list.select(index);
                        return self.accept_completion();
                    }
                }
                if let Some(picker) = &self.rewind_picker {
                    if let Some(index) = picker.list.hit(event.column, event.row) {
                        return self.choose_rewind(index);
                    }
                }
                if let Some(events) = self.press_diagram_bar(event.column, event.row) {
                    return events;
                }
                // A click on a re-pickable field in the welcome banner opens its
                // picker — the same one its status-bar chip opens — and one on
                // a recent session selects it; a click on the session already
                // shown selected, or a double click, opens it.
                let banner_hit = self
                    .banner_hits
                    .iter()
                    .find(|(rect, _)| {
                        event.column >= rect.x
                            && event.column < rect.x + rect.width
                            && event.row == rect.y
                    })
                    .map(|(_, hit)| *hit);
                match banner_hit {
                    Some(BannerHit::Action(action)) => return self.handle_status_action(action),
                    Some(BannerHit::Session(index)) => {
                        if self.recent.click(index) {
                            self.open_recent_session(index);
                        } else if !self.session_search_on() {
                            // The cursor shows in the list; a search keeps
                            // the keyboard on its query, where it shows too.
                            self.chat_focus = true;
                        }
                        return vec![PanelEvent::NeedsRedraw];
                    }
                    None => {}
                }
                let area = self.transcript_area;
                let inside = event.column >= area.x
                    && event.column < area.x + area.width
                    && event.row >= area.y
                    && event.row < area.y + area.height;
                // A row of the state strip: its `✕` (one cell of slack
                // either side) calls it off, the rest of it shows it.
                if let Some(&(_, target, stop)) =
                    self.strip_hits.iter().find(|(y, ..)| *y == event.row)
                {
                    let on_stop = stop && event.column.abs_diff(self.strip_stop_x) <= 1;
                    return self.click_strip(target, on_stop);
                }
                // Under the banner the notices take no clicks: the banner's
                // own rows did above.
                if inside && self.banner_shown() {
                    return vec![];
                }
                if !inside {
                    // A click below the transcript lands on the input: hand focus
                    // back to it so typing resumes. The find bar in its place
                    // took its own clicks before.
                    if self.chat_focus || dropped {
                        self.chat_focus = self.find.is_some();
                        return vec![PanelEvent::NeedsRedraw];
                    }
                    return vec![];
                }
                // The press may start a text selection; only a release
                // without a drag clicks the block under it.
                self.press = Some(self.cell_at(event.column, event.row));
                self.text_selection = None;
            }
            _ => return vec![],
        }
        vec![PanelEvent::NeedsRedraw]
    }
}

/// Write picture `bytes` into `dir` for opening, and return its path. The
/// extension comes from the format the bytes are in, not from the media type
/// the agent claimed, and only a raster format the image panel opens gets
/// its own (anything else is a `.png`), so the system's default application
/// for it is an image viewer. The name comes from the content, so opening the
/// same picture again reuses its file instead of adding one per open. The
/// file is created afresh, never written through a link left at its name.
fn write_picture(dir: &std::path::Path, bytes: &[u8]) -> std::io::Result<std::path::PathBuf> {
    let ext = termide_panel_image::inline::picture_extension(bytes).unwrap_or("png");
    write_content_file(
        dir,
        &format!("picture-{}.{ext}", content_digest(bytes)),
        bytes,
    )
}

/// The first 128 bits of `bytes`' SHA-256, in hex: a file name that stays
/// the same for the same content.
fn content_digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Write `bytes` to `dir/name`, a name derived from the content, without
/// following a link at it: a plain file already holding them is reused, and
/// anything else there is replaced.
fn write_content_file(
    dir: &std::path::Path,
    name: &str,
    bytes: &[u8],
) -> std::io::Result<std::path::PathBuf> {
    use std::io::Write;
    let path = dir.join(name);
    // Two rounds: the second follows removing a stale file at the name.
    for _ in 0..2 {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                if let Err(error) = file.write_all(bytes) {
                    let _ = std::fs::remove_file(&path);
                    return Err(error);
                }
                return Ok(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                // Written by an earlier open: reuse it when it is a plain
                // file holding these bytes, replace it when it is not (cut
                // short, say).
                let meta = std::fs::symlink_metadata(&path)?;
                if meta.is_file()
                    && meta.len() == bytes.len() as u64
                    && std::fs::read(&path)? == bytes
                {
                    return Ok(path);
                }
                std::fs::remove_file(&path)?;
            }
            Err(error) => return Err(error),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod write_picture_tests {
    use super::write_picture;

    const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";

    /// The extension is the format's, whatever type the agent named.
    #[test]
    fn the_extension_follows_the_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let gif = write_picture(dir.path(), GIF).unwrap();
        assert_eq!(gif.extension().and_then(|e| e.to_str()), Some("gif"));
        assert_eq!(std::fs::read(&gif).unwrap(), GIF);
        // Bytes that are no raster image — a page, a vector drawing — open
        // as a `.png`, never as what they are.
        for bytes in [&b"<html><script>x</script>"[..], b"<svg/>", b"#!/bin/sh\n"] {
            let path = write_picture(dir.path(), bytes).unwrap();
            assert_eq!(path.extension().and_then(|e| e.to_str()), Some("png"));
        }
    }

    /// Opening the same picture again reuses its file; another picture gets
    /// its own.
    #[test]
    fn the_same_picture_reuses_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let first = write_picture(dir.path(), GIF).unwrap();
        assert_eq!(write_picture(dir.path(), GIF).unwrap(), first);
        let other = write_picture(dir.path(), b"other").unwrap();
        assert_ne!(other, first);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    /// A file cut short at the name is written over; a link there is
    /// replaced, not written through.
    #[test]
    fn a_stale_file_or_a_link_at_the_name_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_picture(dir.path(), GIF).unwrap();
        std::fs::write(&path, &GIF[..6]).unwrap();
        assert_eq!(write_picture(dir.path(), GIF).unwrap(), path);
        assert_eq!(std::fs::read(&path).unwrap(), GIF);

        #[cfg(unix)]
        {
            let target = dir.path().join("target");
            std::fs::write(&target, "kept").unwrap();
            std::fs::remove_file(&path).unwrap();
            std::os::unix::fs::symlink(&target, &path).unwrap();
            assert_eq!(write_picture(dir.path(), GIF).unwrap(), path);
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "kept");
            assert!(!std::fs::symlink_metadata(&path)
                .unwrap()
                .file_type()
                .is_symlink());
            assert_eq!(std::fs::read(&path).unwrap(), GIF);
        }
    }
}

#[cfg(test)]
mod picture_path_tests {
    use super::{picture_paths, split_words};

    #[test]
    fn words_split_as_a_shell_splits_them() {
        assert_eq!(
            split_words(r#"a\ b.png 'c d.png' "e\"f.png""#).unwrap(),
            ["a b.png", "c d.png", "e\"f.png"]
        );
        assert_eq!(split_words("'open"), None);
    }

    #[test]
    fn only_text_naming_nothing_but_pictures_is_taken() {
        let dir = tempfile::tempdir().unwrap();
        let shot = dir.path().join("Screen Shot.png");
        let photo = dir.path().join("photo.jpg");
        let notes = dir.path().join("notes.txt");
        for path in [&shot, &photo, &notes] {
            std::fs::write(path, b"x").unwrap();
        }
        let cwd = dir.path();
        let escaped = shot.display().to_string().replace(' ', "\\ ");
        assert_eq!(
            picture_paths(&format!("{escaped} {}", photo.display()), cwd),
            Some(vec![shot.clone(), photo.clone()])
        );
        // A path with a bare space, alone on its line.
        assert_eq!(
            picture_paths(&format!("{}\n", shot.display()), cwd),
            Some(vec![shot.clone()])
        );
        assert_eq!(picture_paths("photo.jpg", cwd), Some(vec![photo.clone()]));
        assert_eq!(picture_paths(&notes.display().to_string(), cwd), None);
        assert_eq!(picture_paths("look at photo.jpg", cwd), None);
        assert_eq!(picture_paths("missing.png", cwd), None);
        assert_eq!(picture_paths("", cwd), None);
    }
}
