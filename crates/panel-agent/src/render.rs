//! Rendering: the transcript and the prompt box, the welcome banner, the
//! run controls and state strip, and the status-bar segments.

use crate::runtime::local_minute;
use std::time::{Duration, Instant};

use termide_config::constants::tick_frame;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use termide_agent_core::ThinkingLevel;
use termide_core::model_label::model_label;
use termide_core::{RenderContext, SegmentKind, StatusSegment, ThemeColors};
use termide_panel_image::inline::Graphics;
use termide_richtext::{resolve_line_slots, resolve_slots_in};
use termide_ui::{ScrollBar, ScrollMetrics};

use crate::pan::{pan_line, DiagramSpot};
use crate::toolset::TOOLSET_ACTION;
use crate::transcript::PictureLayout;
use crate::{
    format_tokens, provider_label, shorten_path, single_line, transcript, truncate_title,
    AgentEntry, AgentPanel, BannerHit, Phase, RunButton, ViewButton, AGENT_ACTION,
    CONNECTION_ACTION, CWD_ACTION, LOOP_MAX_ITERATIONS, MODEL_ACTION, MODE_ACTION, OPTIONS_ACTION,
    REASONING_ACTION, SESSION_INFO_ACTION,
};

/// Rows of the welcome banner's logo.
const WELCOME_LOGO_ROWS: usize = 5;

/// Leads a chip's value picked during a run that the run has not reached
/// the step of yet.
const PENDING_MARK: &str = "→ ";

/// The column the banner's values begin at, counted from where its labels
/// begin. Labels are padded to it, never below one space, so a longer label —
/// `Herramientas`, `エージェント` — pushes only its own value right.
const LABEL_COL: usize = 12;

/// Queued messages the state strip shows before folding the rest into a count.
pub(crate) const STATE_QUEUED_ROWS: usize = 3;

/// Which of the self-running tasks a state-strip row stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Autorun {
    Goal,
    Loop,
}

/// `text` with its first letter upper-cased, for a lower-case notice used as
/// a label (`иду к цели` → `Иду к цели`).
pub(crate) fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The glyph of an active `/goal` in the state strip.
pub(crate) const GOAL_GLYPH: &str = "◎";
/// The glyph of an active `/loop` in the state strip.
pub(crate) const LOOP_GLYPH: &str = "↺";

/// An eight-cell fill bar for a 0–100 percentage, e.g. `▰▰▱▱▱▱▱▱` at 25%.
/// Cells round to the nearest, so the bar never runs more than half a cell
/// ahead of or behind the figure it stands beside.
pub(crate) fn context_bar(percent: u64) -> String {
    const CELLS: u64 = 8;
    let filled = ((percent * CELLS + 50) / 100).min(CELLS);
    let mut bar = String::with_capacity(CELLS as usize * 3);
    for i in 0..CELLS {
        bar.push(if i < filled { '▰' } else { '▱' });
    }
    bar
}

/// How long a picture stands still before it is drawn where moving it
/// costs sending it again.
pub(crate) const PICTURE_SETTLE: Duration = Duration::from_millis(150);

/// Where a picture was last framed or drawn on screen — the rows of it in
/// sight, and how many above them the edge cut — since when it has stood
/// there, and whether it was a frame.
pub(crate) struct PictureMotion {
    rect: Rect,
    skip: u16,
    since: Instant,
    framed: bool,
}

/// The most rows a picture takes in a panel of `area`: as tall as half the
/// panel's height or half its width, whichever is more, so a picture in a
/// wide panel is not shrunk to half of a few rows. It leaves the input bar
/// and a couple of rows in sight, though, so the whole picture fits on
/// screen with what it belongs to.
fn picture_max_rows(area: Rect, cell_px: (u16, u16)) -> u16 {
    let (cw, ch) = (u32::from(cell_px.0.max(1)), u32::from(cell_px.1.max(1)));
    let half_height = u32::from(area.height / 2);
    let half_width = u32::from(area.width / 2) * cw / ch;
    let room = u32::from(area.height.saturating_sub(4)).max(half_height);
    let rows = half_height.max(half_width).min(room);
    (rows as u16).max(1)
}

/// A box of `rect`'s size where a picture goes, drawn while it moves.
fn draw_picture_frame(rect: Rect, style: Style, buf: &mut Buffer) {
    let (right, bottom) = (
        rect.right().saturating_sub(1),
        rect.bottom().saturating_sub(1),
    );
    for y in rect.top()..rect.bottom() {
        for x in rect.left()..rect.right() {
            let symbol = match (x == rect.left(), x == right, y == rect.top(), y == bottom) {
                _ if rect.width == 1 || rect.height == 1 => "░",
                (true, _, true, _) => "┌",
                (_, true, true, _) => "┐",
                (true, _, _, true) => "└",
                (_, true, _, true) => "┘",
                (_, _, true, _) | (_, _, _, true) => "─",
                (true, _, _, _) | (_, true, _, _) => "│",
                _ => " ",
            };
            buf[(x, y)].set_symbol(symbol).set_style(style);
        }
    }
}

impl AgentPanel {
    /// Ask the terminal for its graphics, once, when the transcript first
    /// lays out a picture. Called on a tick: the query writes to the terminal
    /// and reads its answer, which it must not do while a frame is drawn.
    /// Returns whether the pictures can now be drawn.
    pub(crate) fn ask_graphics(&mut self) -> bool {
        if self.graphics_asked || !self.transcript.has_pictures() {
            return false;
        }
        self.graphics_asked = true;
        self.graphics = Graphics::detect();
        self.graphics.is_some()
    }

    /// Whether a picture shown as a frame while it moved has now stood
    /// still long enough to be drawn, so the panel redraws.
    pub(crate) fn pictures_settled(&self) -> bool {
        self.picture_spots
            .values()
            .any(|motion| motion.framed && motion.since.elapsed() >= PICTURE_SETTLE)
    }

    /// Draw the transcript's pictures over the rows held for them, a picture
    /// cut by the edge only the rows of it in sight: Kitty and half blocks
    /// leave the rest out, Sixel and iTerm2 send those rows as a picture of
    /// their own. Where moving a picture means sending it again (Sixel,
    /// iTerm2), one that has moved since the last frame — scrolled, or
    /// pushed up by what the agent writes — is a frame until it stands still
    /// for [`PICTURE_SETTLE`], so a scroll sends rows of text, not pictures.
    fn draw_pictures(&mut self, area: Rect, height: u16, buf: &mut Buffer) {
        let Some(graphics) = self.graphics.as_ref() else {
            return;
        };
        self.pictures.next_frame();
        let (top, bottom) = (self.top, self.top + height as usize);
        let before = std::mem::take(&mut self.picture_spots);
        let frame_style = Style::default().fg(self.colors.disabled);
        for spot in self.transcript.pictures() {
            // The rows of it in sight: a picture cut by an edge shows them.
            let (first, end) = (
                spot.line.max(top),
                (spot.line + spot.rows as usize).min(bottom),
            );
            if first >= end {
                continue;
            }
            let Some(data) = self.transcript.picture_data(spot.item, spot.ordinal) else {
                continue;
            };
            let skip = (first - spot.line) as u16;
            let rect = Rect {
                x: area.x + spot.col,
                y: area.y + (first - top) as u16,
                width: spot.cols,
                height: (end - first) as u16,
            };
            let since = match before.get(&spot.key) {
                Some(motion) if motion.rect == rect && motion.skip == skip => motion.since,
                _ => Instant::now(),
            };
            let framed = !graphics.moves_cheaply() && since.elapsed() < PICTURE_SETTLE;
            if framed {
                draw_picture_frame(rect, frame_style, buf);
            } else {
                self.pictures.draw_part(
                    graphics,
                    spot.key,
                    data,
                    (spot.cols, spot.rows),
                    skip,
                    rect,
                    buf,
                );
            }
            self.picture_spots.insert(
                spot.key,
                PictureMotion {
                    rect,
                    skip,
                    since,
                    framed,
                },
            );
        }
    }

    /// The active goal as a sentence (`Goal: … — turn 3`), for a bare
    /// `/goal`; `None` without one.
    pub(crate) fn goal_status(&self) -> Option<String> {
        let task = self.goal_task.as_ref()?;
        Some(termide_i18n::t().agent_unfinished_goal_fmt(&single_line(&task.goal), task.iterations))
    }

    /// The active loop as a sentence (`Loop (5m): … — run 3 of 100, next
    /// run in 4m`), for a bare `/loop`; `None` without one.
    pub(crate) fn loop_status(&self) -> Option<String> {
        let task = self.loop_task.as_ref()?;
        let t = termide_i18n::t();
        let interval = match task.interval {
            Some(d) => termide_i18n::duration(d),
            None => t.agent_unfinished_back_to_back().to_string(),
        };
        let mut line = t.agent_unfinished_loop_fmt(
            &interval,
            &single_line(&task.prompt),
            task.iterations,
            LOOP_MAX_ITERATIONS,
        );
        if let Some(until) = &task.until {
            line.push_str(", ");
            line.push_str(&t.agent_unfinished_loop_until_fmt(&single_line(until)));
        }
        if let Some(wait) = self.loop_wait() {
            line.push_str(", ");
            line.push_str(&t.agent_unfinished_loop_due_fmt(&wait));
        }
        Some(line)
    }

    /// What is left of the active loop's wait for its next run, rounded up
    /// to the second; `None` while a run is in flight or due.
    pub(crate) fn loop_wait(&self) -> Option<String> {
        let at = self.loop_task.as_ref()?.next_at?;
        let left = at.saturating_duration_since(Instant::now());
        (!left.is_zero()).then(|| {
            termide_i18n::duration(Duration::from_secs(
                left.as_secs() + u64::from(left.subsec_nanos() > 0),
            ))
        })
    }

    /// The streaming block's live meta line: the same right-aligned zone a
    /// finished block shows, but with the block glyph, the ticking elapsed time
    /// (and a live token estimate while generating) and, in place of the status
    /// check, an animated spinner. Sits after the last block, animating on the
    /// panel's ~10 fps redraw while busy; `None` when idle.
    pub(crate) fn live_footer_lines(&self, width: u16) -> Vec<Line<'static>> {
        // A stop under way: the line ticks how long the stop takes, in place
        // of the run clock and whatever the turn was doing.
        if let Some(stopping) = self.stop_requested.filter(|_| self.is_busy()) {
            let elapsed = stopping.elapsed();
            let warn = Style::default().fg(self.colors.warning);
            return vec![transcript::right_meta(
                width,
                vec![
                    Span::styled(
                        format!("{} ", termide_i18n::t().agent_notice_stopping()),
                        warn,
                    ),
                    Span::styled(
                        format!("{} ", tick_frame(elapsed)),
                        warn.add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        termide_i18n::duration(elapsed),
                        Style::default().fg(self.colors.disabled),
                    ),
                ],
            )];
        }
        let Some(activity) = self.activity.as_ref() else {
            return Vec::new();
        };
        let dim = Style::default().fg(self.colors.disabled);
        let mut lines: Vec<Line<'static>> = Vec::new();
        // Until the first token, a prefill line in the shape of a finished
        // block's `⏫` meta: the time the model has been reading and what it
        // reads. A server that reports its progress gets a bar, the tokens
        // read of the total and the speed over those not served from its
        // cache; any other gets the loop's estimate of the prompt (the exact
        // count arrives with the turn's usage). A long context re-read after
        // reopening a session otherwise shows nothing but the run clock.
        // An external agent's message starts with its first text, so it has
        // no prefill to show.
        let reading = match activity.phase {
            Phase::Prefill => true,
            Phase::Compact | Phase::Judge => activity.first_token.is_none(),
            Phase::Generating | Phase::Tool => false,
        };
        // A request waiting for a free slot of its connection is not being
        // read yet: the line says it waits, and how many wait before it.
        if let (Some(ahead), true) = (activity.queued, reading) {
            let t = termide_i18n::t();
            let waiting = if ahead == 0 {
                t.agent_queued().to_string()
            } else {
                t.agent_queued_ahead_fmt(ahead)
            };
            let dur = transcript::fmt_dur(activity.msg_start.elapsed().as_millis() as u32);
            lines.push(transcript::right_meta(
                width,
                vec![Span::styled(format!("⏳ {dur} {waiting}"), dim)],
            ));
        } else if reading && !self.external {
            let prefill_ms = activity.msg_start.elapsed().as_millis() as u32;
            let dur = transcript::fmt_dur(prefill_ms);
            let text = match (activity.prefill, activity.prompt_tokens) {
                (Some((processed, total, cached)), _) => Some(format!(
                    "⏫ {dur} {} (↑{}/{}, {})",
                    context_bar(processed * 100 / total.max(1)),
                    format_tokens(processed),
                    format_tokens(total),
                    transcript::fmt_speed(processed.saturating_sub(cached), prefill_ms)
                )),
                (None, Some(prompt)) => Some(format!("⏫ {dur} (↑~{})", format_tokens(prompt))),
                (None, None) => None,
            };
            if let Some(text) = text {
                lines.push(transcript::right_meta(width, vec![Span::styled(text, dim)]));
            }
        }
        // While tokens stream (an answer or reasoning), a generation line in the
        // same shape as a finished block's `✍️` meta, with the live estimate.
        // Only while tokens stream: once a tool runs the message's first token
        // is still known (the cost needs it), but nothing is being generated.
        // An external agent sends its text in bursts and reports no tokens, so
        // there is no generation to time: none is shown for it.
        if let (Phase::Generating | Phase::Compact | Phase::Judge, Some(first_token), false) =
            (activity.phase, activity.first_token, self.external)
        {
            let gen_ms = first_token.elapsed().as_millis() as u32;
            let tokens = activity.est_tokens();
            lines.push(transcript::right_meta(
                width,
                vec![Span::styled(
                    format!(
                        "✍\u{fe0f} {} (↓{}, {})",
                        transcript::fmt_dur(gen_ms),
                        format_tokens(tokens),
                        transcript::fmt_speed(tokens, gen_ms)
                    ),
                    dim,
                )],
            ));
        }
        // The run clock: an animated glyph and the time since the request.
        // Its own glyph keeps it apart from a block's `🕒`, and when the run
        // ends it freezes on the answer (or on the run's closing line).
        let elapsed = self
            .run_start
            .map_or_else(|| activity.msg_start.elapsed(), |start| start.elapsed());
        lines.push(transcript::right_meta(
            width,
            vec![
                Span::styled(
                    format!("{} ", tick_frame(elapsed)),
                    Style::default()
                        .fg(self.colors.info)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(transcript::fmt_dur(elapsed.as_millis() as u32), dim),
            ],
        ));
        lines
    }

    /// The session's token totals: `↑` the prompt tokens billed in full
    /// (uncached input and cache writes), `↻` those the cache served (when
    /// any), `↓` the output.
    pub(crate) fn token_totals(&self) -> String {
        self.meter.label()
    }

    /// The model as the banner and the chip show it: a spinner while an
    /// external agent is still starting, `auto` while the model is left to
    /// the provider and not known yet, else its name (see [`Self::model_name`];
    /// its id when none is known).
    pub(crate) fn model_display(&self) -> String {
        if self.external && self.runtime.is_starting() {
            termide_config::constants::spinner_frame().to_string()
        } else if self.model.id.is_empty() {
            "auto".to_string()
        } else {
            self.model_name(&self.model.id)
        }
    }

    /// The Agent chip: the agent, marked `→` while a run in flight has not
    /// reached the step it switches to it at, or the one the session
    /// restarts as once the run is over.
    fn agent_chip(&self) -> String {
        if let Some(name) = self.switch.deferred_agent() {
            return format!("{PENDING_MARK}{name}");
        }
        match self.switch.running_agent() {
            Some(running) if running != self.agent => format!("{PENDING_MARK}{}", self.agent),
            _ => self.agent.clone(),
        }
    }

    /// The Model chip: the model, marked `→` while a run in flight has not
    /// reached the step it switches to it at.
    fn model_chip(&self) -> String {
        let shown = self.model_display();
        match self.switch.running_model() {
            Some(running) if running.id != self.model.id => format!("{PENDING_MARK}{shown}"),
            _ => shown,
        }
    }

    /// The Reasoning chip: the level the model gets, marked `→` while a run
    /// in flight has not reached the step it switches to it at.
    fn reasoning_chip(&self, levels: &[ThinkingLevel]) -> String {
        let label = Self::thinking_label(self.effective_thinking(levels), levels);
        let Some(running) = self.switch.running_model() else {
            return label;
        };
        let before = self.provider.thinking_levels(&running.id);
        let was = Self::thinking_label(running.thinking.nearest(&before), &before);
        if was == label {
            label
        } else {
            format!("{PENDING_MARK}{label}")
        }
    }

    /// The human name of model `id`: the one an external agent advertised
    /// for it, or the connection's model list gave it when its picker last
    /// listed them, else the id itself.
    pub(crate) fn model_name(&self, id: &str) -> String {
        if !self.external {
            let name = self
                .model_names
                .iter()
                .find(|model| model.id == id)
                .and_then(|model| model.name.as_deref());
            return model_label(id, name);
        }
        let models = self.runtime.available_models();
        let name = models
            .iter()
            .find(|model| model.id == id)
            .map(|model| model.name.as_str());
        model_label(id, name)
    }

    /// The connection as the status-bar chip shows it: its name alone, the
    /// protocol only when it has no name; marked `→` while a run in flight
    /// has not reached the step it moves to it at.
    pub(crate) fn connection_chip(&self) -> String {
        if let Some(name) = self.switch.deferred_connection() {
            format!("{PENDING_MARK}{name}")
        } else if self.connection.is_empty() {
            provider_label(&self.provider_kind).to_string()
        } else if self.switch.connection_waits() {
            format!("{PENDING_MARK}{}", self.connection)
        } else {
            self.connection.clone()
        }
    }

    /// The connection as the banner shows it: its name beside the protocol.
    pub(crate) fn connection_display(&self) -> String {
        let kind = provider_label(&self.provider_kind);
        if self.connection.is_empty() {
            kind.to_string()
        } else {
            format!("{} · {kind}", self.connection)
        }
    }

    pub(crate) fn input_rows(&self, available: u16, width: u16) -> u16 {
        // Size by wrapped (visual) rows so a long prompt grows the box instead
        // of being clipped; the `› ` prompt takes two columns. It grows up to
        // half the panel, leaving the other half to the conversation, and
        // scrolls beyond that.
        let text_width = width.saturating_sub(2).max(1) as usize;
        let rows = termide_ui::input_bar::wrapped_row_count(&self.input_area().text(), text_width)
            .max(1) as u16;
        rows.min((available / 2).max(1))
            .min(available.saturating_sub(2).max(1))
    }

    /// The current agent's catalog entry, looked up again only when the
    /// agent changed; an agent the catalog does not list has an empty one.
    pub(crate) fn agent_entry(&mut self) -> &AgentEntry {
        if self
            .agent_entry
            .as_ref()
            .is_none_or(|entry| entry.name != self.agent)
        {
            let entry = self
                .catalog
                .list()
                .into_iter()
                .find(|entry| entry.name == self.agent)
                .unwrap_or_else(|| AgentEntry {
                    name: self.agent.clone(),
                    description: String::new(),
                    icon: None,
                });
            self.agent_entry = Some(entry);
        }
        self.agent_entry.as_ref().expect("filled above")
    }

    /// The agent's description from its definition, empty when it has
    /// none; the banner shows it under the agent's name.
    pub(crate) fn agent_description(&mut self) -> String {
        self.agent_entry().description.clone()
    }

    /// Rows the banner's fields take, before its list of sessions: the
    /// agent's name as the title, its description (when it has one), a
    /// blank, cwd, connection, model and tools (when they are termide's).
    pub(crate) fn banner_field_rows(&mut self) -> usize {
        5 + usize::from(!self.agent_description().is_empty()) + usize::from(self.has_toolset())
    }

    /// The welcome banner shown while the session is empty, in place of the
    /// transcript: a logo on the left and what the agent is set up with
    /// (agent, directory, connection, model) on the right, at the top, then
    /// what the panel reported before the first request (`notices`, past a
    /// dashed rule), then the recent sessions. The three scroll as one
    /// document, so on a short panel the fields make way for the list. On a
    /// narrow panel the logo is dropped and only the details show. The
    /// list's keyboard cursor is drawn only while `panel_focused`, so a
    /// background panel does not draw the eye. Returns the document's rows,
    /// for the scrollbar.
    pub(crate) fn render_welcome(
        &mut self,
        area: Rect,
        buf: &mut Buffer,
        colors: &ThemeColors,
        panel_focused: bool,
        notices: &[Line<'static>],
    ) -> usize {
        const LOGO: [&str; WELCOME_LOGO_ROWS] = [
            "╭───────╮",
            "│ ▀█ █▀ │",
            "│ ▄▀▀▀▄ │",
            "│  ▀▀▀  │",
            "╰TERMIDE╯",
        ];
        self.banner_hits.clear();
        if area.width < 14 || area.height == 0 {
            return 0;
        }
        let logo_w = LOGO
            .iter()
            .map(|l| termide_ui::str_display_width(l))
            .max()
            .unwrap_or(0) as u16;
        let gap = 3u16;
        // A session search shows the list alone: the fields and the logo
        // beside them make way for its matches.
        let searching = self.session_search_on();
        let show_logo = area.width >= logo_w + gap + 22 && !searching;
        let info_x = area.x + 2 + if show_logo { logo_w + gap } else { 0 };
        let info_w = (area.x + area.width).saturating_sub(info_x + 1);
        // The list of sessions starts below the logo, so it takes the logo's
        // column and the width that comes with it.
        let list_x = area.x + 2;
        let list_w = (area.x + area.width).saturating_sub(list_x + 1);
        // The notices keep the transcript's full width.
        let text_w = area.width.saturating_sub(1).max(1);

        let accent = Style::default()
            .fg(colors.info)
            .add_modifier(Modifier::BOLD);
        let dim = Style::default().fg(colors.disabled);
        let fg = Style::default().fg(colors.fg);
        // A re-pickable value (cwd, connection, model, tools) is drawn bold in
        // the accent colour, so it reads as clickable; a fixed one is plain.
        // The click itself is wired through `banner_hits` below.
        let link = Style::default()
            .fg(colors.info)
            .add_modifier(Modifier::BOLD);
        let field = |name: &str, value: String, clickable: bool| -> Line<'static> {
            // Padded to the column the values share, in cells rather than by
            // `{:width$}` so a label of another script and length is measured
            // honestly; at least one space always divides it from its value.
            let pad = LABEL_COL
                .saturating_sub(termide_ui::str_display_width(name))
                .max(1);
            Line::from(vec![
                Span::styled(format!("{name}{}", " ".repeat(pad)), dim),
                Span::styled(value, if clickable { link } else { fg }),
            ])
        };
        let cwd = shorten_path(&self.cwd, (info_w as usize).saturating_sub(LABEL_COL));
        // Each entry is a line and, when clicking it does something (re-pick a
        // choice, open a session), what that click does.
        let t = termide_i18n::t();
        // The title is the agent's name, re-pickable with a click, and its
        // description, when it has one, goes under it.
        let mut fields: Vec<(Line<'static>, Option<BannerHit>)> = vec![(
            Line::styled(self.agent.clone(), accent),
            Some(BannerHit::Action(AGENT_ACTION)),
        )];
        let description = self.agent_description();
        if !description.is_empty() {
            fields.push((Line::styled(description, fg), None));
        }
        fields.extend([
            (Line::from(""), None),
            // The directory moves only while the panel is idle.
            (
                field(t.agent_banner_cwd(), cwd, !self.is_busy()),
                (!self.is_busy()).then_some(BannerHit::Action(CWD_ACTION)),
            ),
            (
                field(
                    t.agent_banner_connection(),
                    self.connection_display(),
                    self.connections.is_some(),
                ),
                self.connections
                    .is_some()
                    .then_some(BannerHit::Action(CONNECTION_ACTION)),
            ),
            (
                field(t.agent_banner_model(), self.model_display(), true),
                Some(BannerHit::Action(MODEL_ACTION)),
            ),
        ]);
        // What the session may use, re-pickable before the first request,
        // when switching it off keeps it out of the context altogether.
        if self.has_toolset() {
            let (on, all) = self.toolset_counts();
            fields.push((
                field(t.agent_banner_tools(), format!("{on}/{all}"), true),
                Some(BannerHit::Action(TOOLSET_ACTION)),
            ));
        }
        debug_assert_eq!(fields.len(), self.banner_field_rows());

        // The document, row by row: what each row shows, at which column and
        // width, and what a click on it does.
        let mut doc: Vec<(Line<'static>, u16, u16, Option<BannerHit>)> = Vec::new();
        if !searching {
            for (line, hit) in fields {
                doc.push((line, info_x, info_w, hit));
            }
        }
        if !notices.is_empty() && !searching {
            doc.push((
                transcript::separator(text_w + 1, colors),
                area.x,
                text_w,
                None,
            ));
            for line in notices {
                doc.push((line.clone(), area.x, text_w, None));
            }
        }
        // This directory's other sessions, newest first, one click (or
        // Tab, the arrows and Enter) away. The sessions go under the heading
        // rather than beside it, so their titles get the full width.
        if !self.recent.shown().is_empty() || searching {
            if !searching {
                doc.push((Line::from(""), list_x, list_w, None));
            }
            // How many there are, and while searching how many of them match.
            let count = if searching {
                format!("{}/{}", self.recent.shown().len(), self.recent.total())
            } else {
                self.recent.total().to_string()
            };
            doc.push((
                Line::styled(format!("{} ({count})", t.agent_banner_sessions()), dim),
                list_x,
                list_w,
                None,
            ));
        }
        // Until the first list of them lands from its worker.
        if !searching && self.recent.loading() {
            doc.push((Line::from(""), list_x, list_w, None));
            doc.push((
                Line::styled(t.busy_listing_sessions().to_string(), dim),
                list_x,
                list_w,
                None,
            ));
        }
        if searching && self.recent.shown().is_empty() {
            doc.push((
                Line::styled(t.agent_session_search_empty().to_string(), dim),
                list_x,
                list_w,
                None,
            ));
        }
        let list_start = doc.len();
        // A search's matched letters stand out in the title: bold and
        // underlined, over the title's own accent.
        let hit_style = link.add_modifier(Modifier::UNDERLINED);
        for (index, summary) in self.recent.shown().iter().enumerate() {
            // Only the title is in the accent colour; the date before it is
            // dim.
            let mut spans = vec![Span::styled(
                format!("{}  ", local_minute(summary.modified)),
                dim,
            )];
            spans.extend(termide_ui::fuzzy::highlight(
                &truncate_title(&summary.display_label()),
                self.recent.hit(index),
                link,
                hit_style,
            ));
            doc.push((
                Line::from(spans),
                list_x,
                list_w,
                Some(BannerHit::Session(index)),
            ));
        }
        // A blank row above the banner only when the whole document fits
        // anyway, so a short panel spends none of its rows on it.
        let height = area.height as usize;
        let margin = usize::from(height > doc.len());
        let total = doc.len() + margin;
        let list_start = list_start + margin;
        // The logo starts on the title's row.
        let logo_row = margin;

        // A notice arriving above the list while it is scrolled moves the
        // view along with it, so the session under the pointer stays put.
        let list_was = self.recent.place_at(list_start);
        if self.banner_top > 0 {
            self.banner_top = (self.banner_top + list_start).saturating_sub(list_was);
        }
        self.banner_rows = total;
        self.banner_top = self.banner_top.min(total.saturating_sub(height));

        // A search shows its cursor while the query has the keyboard too: the
        // arrows move it from there.
        let cursor_shown = (self.chat_focus || searching) && panel_focused;
        self.recent.set_cursor_drawn(cursor_shown);
        let top = self.banner_top;
        for screen_row in 0..height.min(total - top) {
            let row = top + screen_row;
            let y = area.y + screen_row as u16;
            if show_logo && (logo_row..logo_row + WELCOME_LOGO_ROWS).contains(&row) {
                buf.set_stringn(
                    area.x + 2,
                    y,
                    LOGO[row - logo_row],
                    logo_w as usize,
                    Style::default().fg(colors.info),
                );
            }
            let Some((line, x, w, hit)) = row.checked_sub(margin).and_then(|i| doc.get(i)) else {
                continue;
            };
            buf.set_line(*x, y, line, *w);
            // The whole field row is the click target, so the label is as good
            // as the value; an external agent still routes the click, and its
            // action answers with the "unsupported" notice. A row scrolled out
            // of view takes no clicks.
            if let Some(hit) = hit {
                self.banner_hits.push((
                    Rect {
                        x: *x,
                        y,
                        width: *w,
                        height: 1,
                    },
                    *hit,
                ));
            }
            // The session under the keyboard cursor is shown inverted, like
            // a selected chat block.
            if cursor_shown && *hit == Some(BannerHit::Session(self.recent.selected())) {
                for x in *x..*x + *w {
                    buf[(x, y)].set_style(Style::default().fg(colors.bg).bg(colors.fg));
                }
            }
        }
        total
    }

    /// The run controls the current state offers: pause and stop while the
    /// agent works, continue in place of pause once a pause is asked for or
    /// has taken effect, stop alone while a stop is under way, none while
    /// idle.
    pub(crate) fn run_buttons(&self) -> Vec<RunButton> {
        // Following another agent's task in a panel: take it over, stop it.
        // A view over the layout has its controls as buttons in place of the
        // prompt (`render_view_buttons`).
        if self.is_delegate() {
            // A task that is over has nothing left to stop or take.
            if self.in_overlay || self.watched_task_over() {
                return Vec::new();
            }
            return vec![RunButton::TakeOver, RunButton::Stop];
        }
        let paused = (self.paused || self.retry_wait.is_some()) && !self.is_busy();
        if self.is_busy() && self.stop_requested.is_some() {
            vec![RunButton::Stop]
        } else if paused || (self.is_busy() && self.pause_requested) {
            vec![RunButton::Continue, RunButton::Stop]
        } else if self.is_busy() && self.runtime.capabilities().can_pause {
            vec![RunButton::Pause, RunButton::Stop]
        } else if self.is_busy() {
            // An external agent runs its own loop: it can be stopped, not paused.
            vec![RunButton::Stop]
        } else {
            Vec::new()
        }
    }

    /// A run control's color: the panel border's accent at rest, so a
    /// control reads as part of the frame rather than engaged just because
    /// a run is on; continue is green and stop red only while the pause or
    /// stop they stand for is under way. A panel in the background dims
    /// them all to the inactive border color, as it does its frame.
    pub(crate) fn run_button_color(&self, button: RunButton, focused: bool) -> Color {
        if !focused {
            return self.colors.border;
        }
        match button {
            RunButton::Pause => self.colors.border_focused,
            RunButton::Continue => self.colors.success,
            RunButton::Stop if self.stop_requested.is_some() => self.colors.error,
            RunButton::Stop | RunButton::TakeOver => self.colors.border_focused,
        }
    }

    /// `panel_focused` colors the run controls; `focused` (the input's own
    /// focus) brightens the bar's border.
    pub(crate) fn render_input(
        &mut self,
        area: Rect,
        buf: &mut Buffer,
        focused: bool,
        panel_focused: bool,
    ) {
        let colors = self.colors;
        self.view_buttons.clear();
        if self.in_overlay && self.is_delegate() {
            self.run_buttons.clear();
            self.render_view_buttons(area, buf, panel_focused);
            return;
        }
        // The run controls sit at the right end of the top border, always in
        // view whatever the transcript's scroll.
        self.run_buttons = self.run_buttons();
        let buttons = self
            .run_buttons
            .iter()
            .map(|&button| {
                let label = match button {
                    RunButton::Pause => "[‖]",
                    RunButton::Continue => "[▶]",
                    RunButton::Stop => "[■]",
                    RunButton::TakeOver => "[✎]",
                };
                (
                    label.to_string(),
                    Style::default().fg(self.run_button_color(button, panel_focused)),
                )
            })
            .collect();
        self.input.set_border_buttons(buttons);
        // Shell mode shows in the prompt marker and the placeholder, so what
        // Enter will do is visible before anything is typed.
        let t = termide_i18n::t();
        let (label, prompt_style, placeholder) = if self.shell_mode {
            (
                "$ ",
                Some(
                    Style::default()
                        .fg(colors.info)
                        .add_modifier(Modifier::BOLD),
                ),
                t.agent_input_placeholder_shell(),
            )
        } else {
            ("", None, t.agent_input_placeholder())
        };
        // A task another agent runs here: the input takes nothing and says
        // whose it is, and how to stop it or take it over.
        let (label, prompt_style, placeholder) = match self.delegate_placeholder() {
            Some(text) => (
                "& ",
                Some(
                    Style::default()
                        .fg(colors.info)
                        .add_modifier(Modifier::BOLD),
                ),
                text,
            ),
            None => (label, prompt_style, placeholder.to_string()),
        };
        // The session search titles the box's border, so the query reads as
        // one, and counts its matches at the other end.
        let (label, prompt_style, placeholder) = if self.session_search_on() {
            self.input.set_border_slots(
                format!(" {} ", t.agent_session_search_title()),
                format!(" {}/{} ", self.recent.shown().len(), self.recent.total()),
            );
            ("", None, t.agent_session_search_placeholder().to_string())
        } else {
            self.input.set_border_slots(String::new(), String::new());
            (label, prompt_style, placeholder)
        };
        self.input.set_label(0, label);
        self.input.set_prompt_style(prompt_style);
        self.input.set_placeholder(Some(placeholder));
        // The bar's top border is the divider from the content above and
        // brightens while the input is focused; the agent's name lives in the
        // panel title, not here. An input that takes nothing — another
        // agent's task runs here — shows no cursor, and its placeholder.
        let focused = focused && !self.is_delegate();
        self.input.render(area, buf, &colors, focused);
    }

    /// The bottom of a delegate's view over the layout, in place of the
    /// prompt it could not type into: a rule, then a row of buttons,
    /// centred, each with the key that does the same. Whose task it is
    /// the panel's title says.
    fn render_view_buttons(&mut self, area: Rect, buf: &mut Buffer, focused: bool) {
        if area.height == 0 || area.width == 0 {
            return;
        }
        let colors = self.colors;
        let rule = Style::default().fg(if focused {
            colors.border_focused
        } else {
            colors.disabled
        });
        for dx in 0..area.width {
            buf[(area.x + dx, area.y)].set_symbol("─").set_style(rule);
        }
        // Held at its panel's pause: the view says so where it stands still,
        // since nothing else on screen tells why the log stopped growing.
        let paused = self.watch.as_ref().is_some_and(|watch| watch.is_paused());
        if paused || self.watches_unfinished() {
            let t = termide_i18n::t();
            let held = format!(
                " {} {} ",
                transcript::PAUSED_GLYPH,
                if paused {
                    t.agent_strip_paused()
                } else {
                    t.agent_strip_left_unfinished()
                }
            );
            let line = Line::from(Span::styled(
                held,
                Style::default()
                    .fg(colors.info)
                    .add_modifier(Modifier::BOLD),
            ));
            buf.set_line(
                area.x + area.width.saturating_sub(1) / 2,
                area.y,
                &line,
                area.width.saturating_sub(1),
            );
        }
        if area.height < 2 {
            return;
        }
        let t = termide_i18n::t();
        let mut buttons = Vec::new();
        if self.can_carry_on_watched() {
            buttons.push((
                ViewButton::CarryOn,
                format!("{} F5", t.agent_unfinished_continue()),
            ));
        }
        buttons.push((ViewButton::Dock, format!("{} F9", t.agent_view_dock())));
        if !self.watched_task_over() {
            buttons.push((
                ViewButton::TakeOver,
                format!("{} Ctrl+T", t.agent_view_take_over()),
            ));
            buttons.push((ViewButton::Stop, t.agent_view_stop().to_string()));
        }
        buttons.push((ViewButton::Close, format!("{} Esc", t.ui_close())));
        let labels: Vec<(ViewButton, String)> = buttons
            .into_iter()
            .map(|(button, label)| (button, format!("[ {label} ]")))
            .collect();
        const GAP: u16 = 2;
        let width: u16 = labels
            .iter()
            .map(|(_, label)| Span::raw(label.as_str()).width() as u16)
            .sum::<u16>()
            + GAP * labels.len().saturating_sub(1) as u16;
        let y = area.y + 1;
        let mut x = area.x + area.width.saturating_sub(width) / 2;
        let end = area.x + area.width;
        for (button, label) in labels {
            if x >= end {
                break;
            }
            let style = Style::default().fg(colors.fg);
            let (next, _) = buf.set_stringn(x, y, &label, (end - x) as usize, style);
            self.view_buttons.push((
                Rect {
                    x,
                    y,
                    width: next - x,
                    height: 1,
                },
                button,
            ));
            x = next + GAP;
        }
    }

    /// The button under the view of a delegate at a cell, if any.
    pub(crate) fn view_button_at(&self, column: u16, row: u16) -> Option<ViewButton> {
        self.view_buttons
            .iter()
            .find(|(rect, _)| row == rect.y && column >= rect.x && column < rect.x + rect.width)
            .map(|&(_, button)| button)
    }

    /// The body of [`Panel::render`].
    pub(crate) fn render_panel(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        buf.set_style(area, Style::default().fg(self.colors.fg).bg(self.colors.bg));
        // Shown focused, whatever waited is now in front of the user.
        if ctx.is_focused {
            self.attention = false;
            // Seen only if the window is in front too; until then the bell
            // already rung stands.
            if self.host_focused {
                self.rung = false;
            }
        }

        // The input bar carries its own titled top border, which divides it
        // from the content above, so the box is one row taller than its text.
        // The find bar, with a border of its own, takes its place.
        let find_rows = self.find_rows();
        let bar_rows = match find_rows {
            Some(rows) => rows.min(area.height),
            None => self.input_rows(area.height, area.width) + 1,
        };
        // The agent's question sits above the input; when a card is present a
        // plain separator divides it from the transcript (the bar's own border
        // divides the card from the input). When the panel is too short for the
        // card the keys still answer.
        let form_rows = self
            .pending
            .as_ref()
            .map_or(0, |pending| pending.form().height(area.width))
            .min(area.height.saturating_sub(bar_rows + 1));
        let has_separator = form_rows > 0 && area.height > bar_rows + form_rows;
        // The state strip (a pending pause, queued messages) sits between the
        // transcript and the card, leaving the transcript at least one row.
        let text_width = area.width.saturating_sub(1).max(1);
        // Everything that goes on besides the transcript stays in sight
        // here, closest to the input: a block scrolled out of view does not
        // hide that it works.
        let strip_rows = self.strip_rows(text_width);
        let (mut state, strip_at) = self.strip_with_rule(&strip_rows, text_width);
        let room = area
            .height
            .saturating_sub(bar_rows + form_rows + u16::from(has_separator) + 1);
        state.truncate(room as usize);
        let state_rows = state.len() as u16;
        let transcript_height = area
            .height
            .saturating_sub(bar_rows + form_rows + state_rows)
            .saturating_sub(u16::from(has_separator));
        self.transcript_area = Rect {
            x: area.x,
            y: area.y,
            width: area.width,
            height: transcript_height,
        };
        self.input_area = Rect {
            x: area.x,
            y: area.y + area.height - bar_rows,
            width: area.width,
            height: bar_rows,
        };
        let form_area = Rect {
            x: area.x,
            y: self.input_area.y - form_rows,
            width: area.width,
            height: form_rows,
        };

        // The rightmost column is the scrollbar gutter (`text_width` above), so
        // wrapped text never sits under the bar.
        let colors = self.colors;
        let is_light = self.is_light;
        // The streaming block's live meta (ticking time + spinner) sits after
        // the last block while the agent works, animating on the ~10 fps redraw.
        let footer = self.live_footer_lines(text_width);
        self.transcript.set_live_footer(footer);
        // A diagram takes at most half the panel, a picture half its height
        // or half its width (`picture_max_rows`): the work around it stays in
        // sight. The panel's height rather than the transcript's, which the
        // input and the strip change as one types.
        self.transcript
            .set_artifact_rows(Some((area.height / 2).max(1)));
        // The cell size changes with the font or the screen; pictures
        // encoded for the old one would take the wrong number of cells.
        if let Some(graphics) = self.graphics.as_mut() {
            if graphics.refresh_cell_px() {
                self.pictures.clear();
            }
        }
        let layout = self.graphics.as_ref().map(|graphics| PictureLayout {
            cell_px: graphics.cell_px(),
            max_rows: picture_max_rows(area, graphics.cell_px()),
        });
        self.transcript.set_picture_layout(layout);
        let total = self.transcript.lines(text_width).len();
        let max_top = total.saturating_sub(transcript_height as usize);
        if self.follow {
            self.top = max_top;
        } else {
            self.top = self.top.min(max_top);
        }
        if let Some(line) = self.keep_line.take() {
            let below = (line + 1).saturating_sub(transcript_height as usize);
            let top = self.top.max(below).min(line);
            if top != self.top {
                self.top = top;
                self.follow = false;
            }
        }
        // Keep the chat selection valid, on screen, and note the flat-line
        // range to tint — computed now, before `lines` borrows the transcript.
        let item_count = self.transcript.items().len();
        let banner = self.banner_shown();
        let mut selected_range: Option<(usize, usize)> = None;
        // Under the banner the keyboard is in its list of sessions, not on
        // the notices.
        if self.chat_focus && item_count > 0 && !banner {
            self.selected = self
                .transcript
                .selectable_near(self.selected)
                .unwrap_or(item_count - 1);
            // Scrolling stays free while a block is selected: the view is
            // brought to a block only when the selection moves (see
            // `scroll_selected_into_view`), not on every frame. Here we only
            // note the block's flat-line range to tint.
            // The rule or gap around a block stays out of the highlight, and
            // a background panel shows none, so it does not draw the eye.
            if ctx.is_focused && !self.find_typing() {
                selected_range = self.transcript.content_lines_of(self.selected);
            }
        }
        // The wide diagrams on screen, with how far each is panned.
        let rows_shown = self.top..self.top + transcript_height as usize;
        let diagrams: Vec<(DiagramSpot, usize)> = self
            .transcript
            .wide_diagrams()
            .iter()
            .filter(|spot| spot.line <= rows_shown.end && spot.track() >= rows_shown.start)
            .map(|spot| (*spot, self.transcript.pan_of(spot)))
            .collect();
        self.diagram_bars.clear();
        let hits = self.transcript.hits_on(rows_shown);
        let current_match = self
            .theme
            .as_ref()
            .map_or(colors.fg, termide_theme::Theme::current_match_bg);
        let lines = self.transcript.lines(text_width);
        // The block under the chat cursor is shown inverted (text and
        // background swapped), so the selection reads as one solid block.
        let selected_style = Style::default().fg(colors.bg).bg(colors.fg);
        // Rows and first row on screen of what the scrollbar tracks: the
        // banner's document or the transcript.
        let mut scroll = (self.top, total);
        if banner {
            // A fresh session shows a welcome banner in place of the
            // transcript, with what the panel reports before the first
            // request inside it.
            let mut notices: Vec<Line<'static>> = lines.to_vec();
            for line in &mut notices {
                resolve_line_slots(line, &colors, is_light);
            }
            let welcome = Rect {
                height: transcript_height,
                ..area
            };
            let rows = self.render_welcome(welcome, buf, &colors, ctx.is_focused, &notices);
            scroll = (self.banner_top, rows);
        } else {
            // No banner while the session has content, so its click targets go.
            self.banner_hits.clear();
            for row in 0..transcript_height as usize {
                let Some(line) = lines.get(self.top + row) else {
                    break;
                };
                let at = self.top + row;
                let y = area.y + row as u16;
                match diagrams.iter().find(|(spot, _)| spot.covers(at)) {
                    // A panned diagram's row: the mark and the bar stay put.
                    Some((spot, pan)) if *pan > 0 && spot.is_row(at) => {
                        let panned = pan_line(line, usize::from(spot.col), *pan);
                        buf.set_line(area.x, y, &panned, text_width);
                    }
                    // Its track row: the bar, then its own scrollbar.
                    Some((spot, pan)) if !spot.is_row(at) => {
                        buf.set_line(area.x, y, line, text_width);
                        if let Some(bar) = ScrollBar::render_horizontal_tracked(
                            buf,
                            area.x + spot.col,
                            y,
                            spot.view,
                            ScrollMetrics::new(
                                *pan,
                                usize::from(spot.view),
                                usize::from(spot.cols),
                            ),
                            &colors,
                            ctx.is_focused,
                        ) {
                            self.diagram_bars.push((*spot, bar));
                        }
                    }
                    _ => {
                        buf.set_line(area.x, y, line, text_width);
                    }
                }
                // The transcript is laid out in slot colors; the row drawn
                // takes the theme's (see `Transcript::lines`).
                let row_area = Rect::new(area.x, y, text_width, 1);
                resolve_slots_in(buf, row_area, &colors, is_light);
                if selected_range.is_some_and(|(f, l)| self.top + row >= f && self.top + row <= l) {
                    for dx in 0..text_width {
                        let cell = &mut buf[(area.x + dx, area.y + row as u16)];
                        // Success and error keep their hue under the
                        // selection, inverted like the rest: an edit's diff,
                        // a status glyph or a failure still reads as one.
                        let style = if cell.fg == colors.success || cell.fg == colors.error {
                            Style::default().fg(colors.bg).bg(cell.fg)
                        } else {
                            selected_style
                        };
                        cell.set_style(style);
                    }
                }
                // The search's matches, the one it is on apart from the
                // rest. A panned diagram's columns are not where they were.
                let panned = diagrams
                    .iter()
                    .any(|(spot, pan)| *pan > 0 && spot.is_row(at));
                for hit in hits.iter().filter(|hit| hit.line == at && !panned) {
                    let bg = if hit.current {
                        current_match
                    } else {
                        colors.warning
                    };
                    for dx in hit.start.min(text_width as usize)..hit.end.min(text_width as usize) {
                        buf[(area.x + dx as u16, y)]
                            .set_style(Style::default().fg(colors.bg).bg(bg));
                    }
                }
                // The link under the pointer while Ctrl is held, lit whole.
                for &(line, start, end) in self.hovered_link.iter().flatten() {
                    if line != self.top + row {
                        continue;
                    }
                    for dx in start.min(text_width as usize)..end.min(text_width as usize) {
                        buf[(area.x + dx as u16, area.y + row as u16)].set_style(
                            Style::default()
                                .fg(colors.info)
                                .add_modifier(Modifier::UNDERLINED),
                        );
                    }
                }
                // A mouse selection over the text, as a terminal shows one.
                if let Some((start, end)) = self
                    .text_selection
                    .and_then(|sel| sel.columns_on(self.top + row, text_width as usize))
                {
                    for dx in start..end {
                        buf[(area.x + dx as u16, area.y + row as u16)].set_style(
                            Style::default()
                                .fg(colors.selection_fg)
                                .bg(colors.selection_bg),
                        );
                    }
                }
            }
        }
        if !banner {
            self.draw_pictures(area, transcript_height, buf);
        }
        self.scrollbars.vertical = ScrollBar::render_tracked(
            buf,
            ctx.border_right_x.unwrap_or(area.x + area.width - 1),
            area.y,
            transcript_height,
            ScrollMetrics::new(scroll.0, transcript_height as usize, scroll.1),
            &self.colors,
            ctx.is_focused,
        );

        let state_y = area.y + transcript_height;
        for (row, line) in state.iter().enumerate() {
            buf.set_line(area.x, state_y + row as u16, line, text_width);
        }
        // Each row answers a click, its `✕` apart (see `click_strip`).
        self.strip_stop_x = area.x + crate::strip::strip_stop_column(text_width);
        self.strip_hits = strip_rows
            .iter()
            .zip(&strip_at)
            .filter(|(_, at)| **at < state.len())
            .map(|(row, at)| (state_y + *at as u16, row.target, row.stop))
            .collect();
        if has_separator {
            let y = form_area.y - 1;
            let style = Style::default().fg(if ctx.is_focused {
                self.colors.border_focused
            } else {
                self.colors.disabled
            });
            for dx in 0..area.width {
                buf[(area.x + dx, y)].set_symbol("─").set_style(style);
            }
        }
        let input_area = self.input_area;
        if find_rows.is_some() {
            // The prompt's controls are out of sight, and take no clicks.
            self.run_buttons.clear();
            self.view_buttons.clear();
            self.render_find(input_area, buf, ctx.is_focused);
        } else {
            self.render_input(
                input_area,
                buf,
                ctx.is_focused && !self.chat_focus,
                ctx.is_focused,
            );
        }
        if form_rows >= 3 {
            if let Some(pending) = &mut self.pending {
                pending
                    .form_mut()
                    .render(form_area, buf, &colors, ctx.is_focused);
            }
        }
        if ctx.is_focused && transcript_height > 0 {
            // The completion list overlays the bottom of the transcript,
            // right above the input bar.
            let above = Rect {
                x: area.x,
                y: area.y,
                width: area.width,
                height: transcript_height,
            };
            if let Some(list) = &mut self.completion {
                list.render(above, buf, &colors);
            }
            if let Some(picker) = &mut self.rewind_picker {
                picker.list.render(above, buf, &colors);
            }
        }
    }

    /// The body of [`Panel::status_segments`].
    pub(crate) fn segments(&self) -> Vec<StatusSegment> {
        // Separators are the panel's job: the status bar concatenates the
        // segments as given. The knobs sit on the left, the figures flush
        // right; a narrow bar cuts the knobs, never the figures. The live
        // phase is not repeated here: each chat block carries its own byline.
        let t = termide_i18n::t();
        let sep = || StatusSegment::new(" │ ", SegmentKind::Label);
        let mut segments = vec![
            StatusSegment::new(" ", SegmentKind::Label),
            StatusSegment::clickable(t.agent_chip_agent(), SegmentKind::Label, AGENT_ACTION),
            StatusSegment::clickable(self.agent_chip(), SegmentKind::Active, AGENT_ACTION),
        ];
        if self.external {
            // An external agent has its own model and permission model, unless
            // termide judges its calls or maps its modes; the connection chip
            // names the program, the chips it lacks say the rest.
            if self.runtime.capabilities().follows_mode {
                segments.extend([
                    sep(),
                    StatusSegment::clickable(t.agent_chip_mode(), SegmentKind::Label, MODE_ACTION),
                    StatusSegment::clickable(
                        self.mode.get().label(),
                        SegmentKind::Active,
                        MODE_ACTION,
                    ),
                ]);
            }
            // The agent's own reasoning setting and the rest of its settings,
            // when it offers them.
            if let Some(option) = self.acp_thought_option() {
                segments.extend([
                    sep(),
                    StatusSegment::clickable(
                        t.agent_chip_reasoning(),
                        SegmentKind::Label,
                        REASONING_ACTION,
                    ),
                    StatusSegment::clickable(
                        option.current_name().to_string(),
                        SegmentKind::Active,
                        REASONING_ACTION,
                    ),
                ]);
            }
            let extra = self.acp_extra_options();
            if !extra.is_empty() {
                let values: Vec<&str> = extra.iter().map(|option| option.current_name()).collect();
                segments.extend([
                    sep(),
                    StatusSegment::clickable(
                        t.agent_chip_options(),
                        SegmentKind::Label,
                        OPTIONS_ACTION,
                    ),
                    StatusSegment::clickable(
                        values.join(" · "),
                        SegmentKind::Active,
                        OPTIONS_ACTION,
                    ),
                ]);
            }
            if self.has_toolset() {
                let (on, all) = self.toolset_counts();
                segments.extend([
                    sep(),
                    StatusSegment::clickable(
                        t.agent_chip_tools(),
                        SegmentKind::Label,
                        TOOLSET_ACTION,
                    ),
                    StatusSegment::clickable(
                        format!("{on}/{all}"),
                        SegmentKind::Active,
                        TOOLSET_ACTION,
                    ),
                ]);
            }
            // A CLI agent is a connection too: the way back is here.
            if self.connections.is_some() {
                segments.extend([
                    sep(),
                    StatusSegment::clickable(
                        t.agent_chip_connection(),
                        SegmentKind::Label,
                        CONNECTION_ACTION,
                    ),
                    StatusSegment::clickable(
                        self.connection_chip(),
                        SegmentKind::Active,
                        CONNECTION_ACTION,
                    ),
                ]);
            }
        } else {
            segments.extend([
                sep(),
                StatusSegment::clickable(t.agent_chip_mode(), SegmentKind::Label, MODE_ACTION),
                StatusSegment::clickable(self.mode.get().label(), SegmentKind::Active, MODE_ACTION),
            ]);
            // A model that cannot be asked to reason has no level to show.
            let levels = self.thinking_levels();
            if !levels.is_empty() {
                segments.extend([
                    sep(),
                    StatusSegment::clickable(
                        t.agent_chip_reasoning(),
                        SegmentKind::Label,
                        REASONING_ACTION,
                    ),
                    StatusSegment::clickable(
                        self.reasoning_chip(&levels),
                        SegmentKind::Active,
                        REASONING_ACTION,
                    ),
                ]);
            }
            segments.extend([
                sep(),
                StatusSegment::clickable(t.agent_chip_tools(), SegmentKind::Label, TOOLSET_ACTION),
                StatusSegment::clickable(
                    {
                        let (on, all) = self.toolset_counts();
                        format!("{on}/{all}")
                    },
                    SegmentKind::Active,
                    TOOLSET_ACTION,
                ),
                sep(),
                StatusSegment::clickable(
                    t.agent_chip_connection(),
                    SegmentKind::Label,
                    CONNECTION_ACTION,
                ),
                StatusSegment::clickable(
                    self.connection_chip(),
                    SegmentKind::Active,
                    CONNECTION_ACTION,
                ),
            ]);
        }
        // The agent's model over ACP, when it advertised any: clickable to
        // switch, like the built-in loop's Model chip. While the agent starts
        // the chip holds a spinner, its models not known yet.
        if !self.external || self.acp.has_models() || self.runtime.is_starting() {
            segments.extend([
                sep(),
                StatusSegment::clickable(t.agent_chip_model(), SegmentKind::Label, MODEL_ACTION),
                StatusSegment::clickable(self.model_chip(), SegmentKind::Active, MODEL_ACTION),
            ]);
        }
        segments.push(StatusSegment::spacer());
        if !self.terminal_list.is_empty() {
            segments.push(StatusSegment::new(
                format!("{} ", t.agent_terminals_open_fmt(self.terminal_list.len())),
                SegmentKind::Inactive,
            ));
        }
        let queued = self.queued.0 + self.queued.1;
        if queued > 0 {
            segments.push(StatusSegment::new(
                format!("{} ", t.agent_queued_fmt(queued)),
                SegmentKind::Inactive,
            ));
        }
        // Session token totals, for an external agent too when it reports
        // them. A click on these figures opens the session info, which breaks
        // them down.
        if self.meter.has_spent() {
            segments.push(StatusSegment::clickable(
                format!("{} ", self.token_totals()),
                SegmentKind::Value,
                SESSION_INFO_ACTION,
            ));
        }
        // An external agent's window is known once it reports it; until then
        // the configured fallback would mislead.
        let window_known = !self.external
            || self.runtime.context_usage().is_some()
            || self.meter.logged_fill().is_some();
        if window_known && self.model.context_window > 0 {
            let percent = ((self.meter.context() * 100) / self.model.context_window).min(100);
            let kind = if percent >= 80 {
                SegmentKind::Warn
            } else {
                SegmentKind::Value
            };
            segments.push(StatusSegment::clickable(
                format!(
                    "{}/{} {} ",
                    format_tokens(self.meter.context()),
                    format_tokens(self.model.context_window),
                    context_bar(percent)
                ),
                kind,
                SESSION_INFO_ACTION,
            ));
        }
        segments
    }
}
