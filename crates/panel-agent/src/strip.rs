//! The state strip above the input: what holds right now rather than what
//! happened — the agent's checklist, under its title on the strip's rule, a
//! pause asked for or a retry waited for, the queued messages, an active
//! `/goal` or `/loop`, the running subagents and the commands the
//! agent moved to the background, and the session's terminals. Every row reads the same way: its glyph
//! and what it is, in the accent; what it works on, dim; at the right edge
//! how long it has gone on and, where it can be called off, `✕`. No row
//! spins: the transcript's live line does, once, for the run.

use std::time::{Duration, Instant};

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use termide_agent_core::{ChecklistStatus, TerminalState, ToolCall};
use termide_core::ThemeColors;

use crate::render::{capitalized, Autorun, GOAL_GLYPH, LOOP_GLYPH, STATE_QUEUED_ROWS};
use crate::{single_line, transcript, AgentPanel, PanelEvent, LOOP_MAX_ITERATIONS};

/// The stop button at the right end of a row.
pub(crate) const STRIP_STOP: &str = "✕";

/// What a row stands for, for a click on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StripTarget {
    Pause,
    RetryWait,
    Queued,
    Autorun(Autorun),
    /// A running subagent, by its block's index.
    Task(usize),
    /// A task handed over in the background that still runs, by its place
    /// among the strip's last such rows.
    Delegate(usize),
    /// A delegate parked at a limit, by its place among the strip's last such
    /// rows.
    Parked(usize),
    /// A command the agent moved to the background, by its block's index.
    Background(usize),
    /// One of the session's terminals, by its place in the panel's list.
    Terminal(usize),
    /// A delegated task left unfinished when termide closed, by its place
    /// among the panel's restored delegates: the row above the input, which
    /// opens that session, where its own card asks to carry it on.
    DelegateSession(usize),
    /// A step of the agent's checklist, or a count of its steps left out:
    /// it only shows.
    Checklist,
    /// The count of rows left out.
    More,
    /// The count of subagents' rows left out, which shows them all; or,
    /// with them all shown, the row that folds them back.
    MoreTasks,
}

/// One row of the strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StripRow {
    pub glyph: String,
    /// What it is (`Heading for the goal`), in the accent after the glyph;
    /// empty for a count of rows left out.
    pub label: String,
    /// Short facts about its state, kept whole: dim, after the label.
    pub notes: Vec<String>,
    /// What it works on, dim; cut first when the row is short.
    pub body: String,
    /// What it does right now, dim, before the time (a subagent's last
    /// step); cut to a third of the row.
    pub status: String,
    /// How long it has gone on, in ms.
    pub time: Option<u32>,
    /// Whether `✕` calls it off.
    pub stop: bool,
    pub target: StripTarget,
    pub look: RowLook,
}

/// How a row is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowLook {
    /// The glyph and label in the accent, the rest dim.
    Accent,
    /// A step of the checklist: the step in progress in the accent, the
    /// pending ones plain, the done ones dim behind a green check.
    Checklist(ChecklistStatus),
}

impl StripRow {
    fn new(glyph: &str, label: String, body: String, target: StripTarget) -> Self {
        Self {
            glyph: glyph.to_string(),
            label,
            notes: Vec::new(),
            body,
            status: String::new(),
            time: None,
            stop: false,
            target,
            look: RowLook::Accent,
        }
    }

    fn since(mut self, at: Instant) -> Self {
        self.time = Some(u32::try_from(at.elapsed().as_millis()).unwrap_or(u32::MAX));
        self
    }

    fn stoppable(mut self) -> Self {
        self.stop = true;
        self
    }

    /// A count of rows left out, under the glyph of the rows it stands for.
    fn more(glyph: &str, text: String) -> Self {
        Self::new(glyph, String::new(), text, StripTarget::More)
    }
}

/// Where a delegated task stands, as its row says it. Every kind of
/// delegate row — waited for, handed over in the background, parked, left
/// unfinished — is drawn from one of these by [`delegate_row`], so they read
/// alike and only what differs shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DelegateState {
    /// Working; what it did last, before the time.
    Running { status: String },
    /// Held at the delegating panel's pause, until the pause lifts.
    Paused,
    /// Stopped by a limit that passes on its own; goes again at `wakes_at`
    /// (unix seconds). Drawn with the retry wait's glyph: it waits as the
    /// panel's own run does at a limit.
    Parked { wakes_at: u64 },
    /// Left unfinished when termide closed; its own session carries it on.
    Unfinished,
}

/// The row of a task delegated to `agent`, its first line as the body.
/// The time and `✕` are the caller's: they differ by where the task runs.
pub(crate) fn delegate_row(
    agent: String,
    task: &str,
    state: DelegateState,
    target: StripTarget,
) -> StripRow {
    let t = termide_i18n::t();
    let (glyph, label) = match state {
        DelegateState::Parked { .. } => (crate::failure::WAIT_GLYPH, t.agent_parked_strip()),
        _ => ("&", t.agent_tool_start_session()),
    };
    let mut row = StripRow::new(glyph, label.to_string(), first_line(task), target);
    row.notes.push(agent);
    match state {
        DelegateState::Running { status } => row.status = status,
        DelegateState::Paused => row.notes.push(t.agent_strip_paused().to_string()),
        DelegateState::Parked { wakes_at } => row.notes.push(crate::failure::clock(wakes_at)),
        DelegateState::Unfinished => row.notes.push(t.agent_strip_left_unfinished().to_string()),
    }
    row
}

/// How many rows the checklist takes at most: a longer one shows the steps
/// around the first one not done, the rest folded into counts.
pub(crate) const STRIP_CHECKLIST_ROWS: usize = 6;

/// The glyph of a checklist step.
fn checklist_glyph(status: ChecklistStatus) -> &'static str {
    match status {
        ChecklistStatus::Done => "✓",
        ChecklistStatus::InProgress => "▸",
        ChecklistStatus::Pending => "○",
    }
}

/// The rows of the checklist `items`: one per step, at most
/// [`STRIP_CHECKLIST_ROWS`]. A longer list keeps in sight the last step done and
/// what follows it, the steps before and after folded into `+N` counts.
pub(crate) fn checklist_rows(items: &[termide_agent_core::ChecklistItem]) -> Vec<StripRow> {
    let row = |glyph: &str, body: String, status: ChecklistStatus| {
        let mut row = StripRow::new(glyph, String::new(), body, StripTarget::Checklist);
        row.look = RowLook::Checklist(status);
        row
    };
    let step = |item: &termide_agent_core::ChecklistItem| {
        row(
            checklist_glyph(item.status),
            single_line(&item.text),
            item.status,
        )
    };
    if items.len() <= STRIP_CHECKLIST_ROWS {
        return items.iter().map(step).collect();
    }
    let shown = STRIP_CHECKLIST_ROWS - 2;
    let open = items
        .iter()
        .position(|item| item.status != ChecklistStatus::Done)
        .unwrap_or(items.len());
    let start = open.saturating_sub(1).min(items.len() - shown);
    let after = items.len() - start - shown;
    let mut rows = Vec::new();
    if start > 0 {
        rows.push(row("✓", format!("+{start}"), ChecklistStatus::Done));
    }
    rows.extend(items[start..start + shown].iter().map(step));
    if after > 0 {
        rows.push(row("○", format!("+{after}"), ChecklistStatus::Pending));
    }
    rows
}

/// The strip's rule carrying the checklist's title and how many of its
/// `total` steps are `done`: `╌╌ Tasks 2/5 ╌╌╌…`, as wide as the plain rule.
fn checklist_rule(
    title: &str,
    done: usize,
    total: usize,
    width: u16,
    colors: &ThemeColors,
) -> Line<'static> {
    let dim = Style::default().fg(colors.disabled);
    let accent = Style::default()
        .fg(colors.info)
        .add_modifier(Modifier::BOLD);
    let width = width.saturating_sub(1) as usize;
    let lead = "╌╌ ";
    let count = format!(" {done}/{total} ");
    let title = termide_ui::path_utils::truncate_right(
        title,
        width.saturating_sub(lead.chars().count() + count.chars().count()),
    );
    let used = lead.chars().count() + termide_ui::str_display_width(&title) + count.chars().count();
    Line::from(vec![
        Span::styled(lead, dim),
        Span::styled(title, accent),
        Span::styled(count, dim),
        Span::styled("╌".repeat(width.saturating_sub(used)), dim),
    ])
}

/// The dim dashed rule closing the checklist off from the rows after it, as
/// wide as the rule above.
fn dashed_rule(width: u16, colors: &ThemeColors) -> Line<'static> {
    Line::from(Span::styled(
        "╌".repeat(width.saturating_sub(1) as usize),
        Style::default().fg(colors.disabled),
    ))
}

/// The first line of `text` that holds anything, trimmed.
fn first_line(text: &str) -> String {
    text.lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim()
        .to_string()
}

/// How many rows the subagents, the background commands and the terminals
/// show each, newest first, before the rest fold into a count: what was just
/// launched stays in sight, and the older ones give way.
pub(crate) const STRIP_GROUP_ROWS: usize = 5;

/// The columns a row's body keeps before its notes are cut.
const MIN_BODY: usize = 10;

/// How wide a command's name may be in the question before stopping it.
const STOP_NAME_WIDTH: u16 = 120;

/// The column of a row's `✕`, from the strip's left edge, for a strip
/// `width` cells wide: the row's last cell is left blank.
pub(crate) fn strip_stop_column(width: u16) -> u16 {
    width.saturating_sub(2)
}

/// The rows drawn `width` cells wide. The glyph, label, notes, time and
/// `✕` stay whole; the body gives way, and a row with no `✕` keeps its
/// place blank so the times line up.
pub(crate) fn strip_lines(
    rows: &[StripRow],
    width: u16,
    colors: &ThemeColors,
) -> Vec<Line<'static>> {
    let dim = Style::default().fg(colors.disabled);
    let accent = Style::default()
        .fg(colors.info)
        .add_modifier(Modifier::BOLD);
    let width = width as usize;
    let cut = |text: &str, room: usize| termide_ui::path_utils::truncate_right(text, room);
    let w = termide_ui::str_display_width;
    rows.iter()
        .map(|row| {
            let (head_style, body_style) = match row.look {
                RowLook::Accent => (accent, dim),
                RowLook::Checklist(ChecklistStatus::InProgress) => (accent, accent),
                RowLook::Checklist(ChecklistStatus::Pending) => {
                    (dim, Style::default().fg(colors.fg))
                }
                RowLook::Checklist(ChecklistStatus::Done) => {
                    (Style::default().fg(colors.success), dim)
                }
            };
            let head = if row.label.is_empty() {
                format!("{} ", row.glyph)
            } else {
                format!("{} {}", row.glyph, row.label)
            };
            let status = if row.status.is_empty() {
                String::new()
            } else {
                format!(" {}", cut(&row.status, width / 3))
            };
            let time = row
                .time
                .map(|ms| format!(" {}", transcript::fmt_dur(ms)))
                .unwrap_or_default();
            let stop = format!(" {}", if row.stop { STRIP_STOP } else { " " });
            let gap = if row.label.is_empty() || row.body.is_empty() {
                ""
            } else {
                "  "
            };
            // The notes give way only where the body would have no room.
            let notes = if row.notes.is_empty() {
                String::new()
            } else {
                let room = width.saturating_sub(
                    w(&head) + w(gap) + w(&status) + w(&time) + w(&stop) + 1 + MIN_BODY,
                );
                cut(&format!(" · {}", row.notes.join(" · ")), room)
            };
            let fixed = w(&head) + w(&notes) + w(gap) + w(&status) + w(&time) + w(&stop) + 1;
            let body = cut(&row.body, width.saturating_sub(fixed));
            let used = fixed - 1 + w(&body);
            let mut spans = vec![
                Span::styled(head, head_style),
                Span::styled(notes, dim),
                Span::styled(format!("{gap}{body}"), body_style),
                Span::raw(" ".repeat(width.saturating_sub(used + 1))),
                Span::styled(status, dim),
                Span::styled(time, dim),
            ];
            spans.push(if row.stop {
                Span::styled(stop, accent)
            } else {
                Span::raw(stop)
            });
            Line::from(spans)
        })
        .collect()
}

impl AgentPanel {
    /// The strip's rows, in order: the agent's checklist (first, under the
    /// title its rule carries), a retry waited for or a pause asked for, the
    /// queued messages (oldest first, as the agent takes them), the goal and
    /// the loop, then the subagents, the background commands and the
    /// terminals (each newest first). Empty when nothing holds.
    pub(crate) fn strip_rows(&mut self, width: u16) -> Vec<StripRow> {
        let t = termide_i18n::t();
        let mut rows = checklist_rows(&self.checklist);
        if let Some(wait) = &self.retry_wait {
            rows.push(
                StripRow::new(
                    crate::failure::WAIT_GLYPH,
                    crate::failure::title(wait.failure.kind),
                    t.agent_strip_retry_at_fmt(
                        &crate::failure::clock(wait.wall),
                        &crate::failure::left_until(wait.wall),
                    ),
                    StripTarget::RetryWait,
                )
                .since(wait.since)
                .stoppable(),
            );
        } else if self.pause_requested {
            // The work handed to delegates stands with the run.
            let held = crate::live::held_of(self.panel_id);
            let mut row = StripRow::new(
                transcript::PAUSED_GLYPH,
                t.agent_strip_pause().to_string(),
                t.agent_strip_after_step().to_string(),
                StripTarget::Pause,
            )
            .since(self.pause_requested_at)
            .stoppable();
            if held > 0 {
                row.notes.push(t.agent_strip_pause_held_fmt(held));
            }
            rows.push(row);
        }
        let queued_label = capitalized(t.agent_state_queued());
        let sent_label = capitalized(t.agent_state_sent());
        // The oldest ones an external agent may already hold, offered to its
        // running turn: they show until the turn logs them, but nothing can
        // take them back, so they have no `✕`.
        let handed = self.runtime.handed_over();
        for (i, (text, since)) in self.queued_texts.iter().enumerate().take(STATE_QUEUED_ROWS) {
            let first = text.trim().lines().next().unwrap_or("").to_string();
            let row = if i < handed {
                StripRow::new("›", sent_label.clone(), first, StripTarget::Queued).since(*since)
            } else {
                StripRow::new("›", queued_label.clone(), first, StripTarget::Queued)
                    .since(*since)
                    .stoppable()
            };
            rows.push(row);
        }
        if self.queued_texts.len() > STATE_QUEUED_ROWS {
            rows.push(StripRow::more(
                "›",
                t.agent_state_queued_more(self.queued_texts.len() - STATE_QUEUED_ROWS)
                    .trim_start_matches(['…', ' '])
                    .to_string(),
            ));
        }
        if let Some(task) = &self.goal_task {
            let mut row = StripRow::new(
                GOAL_GLYPH,
                capitalized(t.agent_notice_goal_working()),
                single_line(&task.goal),
                StripTarget::Autorun(Autorun::Goal),
            )
            .since(task.started)
            .stoppable();
            if task.judging {
                row.notes.push(t.agent_strip_checking().to_string());
            }
            rows.push(row);
        }
        if let Some(task) = &self.loop_task {
            let label = match task.interval {
                Some(d) => t.agent_autorun_loop_every_fmt(&termide_i18n::duration(d)),
                None => t.agent_autorun_loop().to_string(),
            };
            let mut row = StripRow::new(
                LOOP_GLYPH,
                capitalized(&label),
                single_line(&task.prompt),
                StripTarget::Autorun(Autorun::Loop),
            )
            .since(task.started)
            .stoppable();
            row.notes
                .push(format!("{}/{LOOP_MAX_ITERATIONS}", task.iterations));
            if task.judging {
                row.notes.push(t.agent_strip_checking().to_string());
            }
            if let Some(wait) = self.loop_wait() {
                row.notes.push(t.agent_strip_next_fmt(&wait));
            }
            rows.push(row);
        }
        let mut tasks = self.running_tasks();
        tasks.extend(self.background_tasks());
        tasks.extend(self.parked_tasks());
        // Newest first, whatever their kind: a fold leaves out the oldest.
        // Clocks first seen in one frame tie, and the later block goes first.
        tasks.reverse();
        tasks.sort_by_key(|(age, _)| *age);
        let tasks: Vec<StripRow> = tasks.into_iter().map(|(_, row)| row).collect();
        let more = tasks.len().saturating_sub(STRIP_GROUP_ROWS);
        if more == 0 {
            // Nothing left out: the next time there is, it starts folded.
            self.strip_tasks_open = false;
        }
        if self.strip_tasks_open {
            rows.extend(tasks);
            rows.push(StripRow::new(
                "&",
                String::new(),
                "▴".to_string(),
                StripTarget::MoreTasks,
            ));
        } else {
            rows.extend(tasks.into_iter().take(STRIP_GROUP_ROWS));
            if more > 0 {
                rows.push(StripRow::new(
                    "&",
                    String::new(),
                    format!("+{more}"),
                    StripTarget::MoreTasks,
                ));
            }
        }
        rows.extend(self.background_rows(width));
        rows.extend(self.terminal_rows());
        rows.extend(self.restored_rows());
        rows
    }

    /// The rows of the session's terminals: `$ Terminal · name  command`,
    /// the command's time when one runs. `✕` closes the terminal, once
    /// confirmed; elsewhere on the row it opens in a panel.
    fn terminal_rows(&self) -> Vec<StripRow> {
        let t = termide_i18n::t();
        let mut rows: Vec<StripRow> = self
            .terminal_list
            .iter()
            .enumerate()
            // Newest first: the list runs in the order they were opened.
            .rev()
            .take(STRIP_GROUP_ROWS)
            .map(|(index, entry)| {
                let (body, note, time) = match &entry.state {
                    TerminalState::Running { command, elapsed } => {
                        (single_line(command), None, Some(*elapsed))
                    }
                    TerminalState::Idle => (String::new(), Some(t.agent_strip_idle()), None),
                    TerminalState::Exited => (String::new(), Some(t.agent_strip_ended()), None),
                };
                let mut row = StripRow::new(
                    "$",
                    t.agent_strip_terminal().to_string(),
                    body,
                    StripTarget::Terminal(index),
                )
                .stoppable();
                row.notes.push(entry.name.clone());
                row.notes.extend(note.map(str::to_string));
                row.time = time.map(|time| u32::try_from(time.as_millis()).unwrap_or(u32::MAX));
                row
            })
            .collect();
        if self.terminal_list.len() > STRIP_GROUP_ROWS {
            rows.push(StripRow::more(
                "$",
                format!("+{}", self.terminal_list.len() - STRIP_GROUP_ROWS),
            ));
        }
        rows
    }

    /// The rows of the delegated tasks this session left unfinished: each
    /// `& Delegating to · agent · left unfinished  task`, opening that
    /// session when clicked. They hold there until the panel's carry-on card
    /// is answered; a task carried on leaves its row, and the strip's live
    /// rows take it.
    fn restored_rows(&self) -> Vec<StripRow> {
        self.restored_delegates
            .iter()
            .enumerate()
            .map(|(index, delegate)| {
                delegate_row(
                    delegate.agent.clone(),
                    &delegate.task,
                    DelegateState::Unfinished,
                    StripTarget::DelegateSession(index),
                )
            })
            .collect()
    }

    /// The running subagents' rows: `& Delegating to · agent  prompt`, its
    /// last step before the time. The clock of each starts when it is first
    /// seen, and is dropped once the call has returned.
    fn running_tasks(&mut self) -> Vec<(Duration, StripRow)> {
        let now = Instant::now();
        let mut seen = Vec::new();
        let mut rows = Vec::new();
        for (index, call, live) in self.transcript.running_tasks() {
            let start = *self.task_clocks.entry(call.id.clone()).or_insert(now);
            seen.push(call.id.clone());
            let arg = |key: &str| call.arguments[key].as_str().unwrap_or("");
            let status = live
                .unwrap_or("")
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("")
                .trim()
                .to_string();
            let mut row = delegate_row(
                arg("agent").to_string(),
                arg("prompt"),
                DelegateState::Running { status },
                StripTarget::Task(index),
            )
            .since(start);
            // Stopped from its row as one handed over in the background is.
            if crate::live::is_running(self.panel_id, &call.id) {
                row = row.stoppable();
            }
            rows.push((now.saturating_duration_since(start), row));
        }
        self.task_clocks.retain(|id, _| seen.contains(id));
        rows
    }

    /// The rows of the tasks this panel handed over in the background that
    /// still run: worded as a running subagent's, with a `✕` that stops it.
    /// Their calls have returned, so no running block stands for them.
    fn background_tasks(&mut self) -> Vec<(Duration, StripRow)> {
        let now = Instant::now();
        let tasks = crate::live::background_of(self.panel_id);
        self.strip_delegates = tasks.iter().map(|task| task.call.clone()).collect();
        tasks
            .into_iter()
            .enumerate()
            .map(|(index, task)| {
                // Held at the panel's pause, its last step no longer stands:
                // what it does is wait.
                let state = if task.paused {
                    DelegateState::Paused
                } else {
                    DelegateState::Running {
                        status: task.status,
                    }
                };
                let row = delegate_row(task.agent, &task.task, state, StripTarget::Delegate(index))
                    .since(task.started)
                    .stoppable();
                (now.saturating_duration_since(task.started), row)
            })
            .collect()
    }

    /// The rows of the delegates this panel parked at a limit: each waits for
    /// its reset — or for the panel to move to another connection, which wakes
    /// it at once — and answers where a running one would. `✕` gives the task
    /// up; elsewhere on the row its session opens, where it stands paused.
    fn parked_tasks(&mut self) -> Vec<(Duration, StripRow)> {
        let now = termide_agent_core::now_secs();
        let parked = crate::live::parked_of(self.panel_id);
        self.strip_parked = parked.iter().map(|p| p.call.clone()).collect();
        parked
            .into_iter()
            .enumerate()
            .map(|(index, p)| {
                // When it goes again: the reset it named, else the backoff.
                let wakes_at = p
                    .failure
                    .resets_at
                    .filter(|at| *at > now)
                    .unwrap_or(p.wake_at);
                let row = delegate_row(
                    p.agent,
                    &p.task,
                    DelegateState::Parked { wakes_at },
                    StripTarget::Parked(index),
                )
                .stoppable();
                (Duration::from_secs(now.saturating_sub(p.since)), row)
            })
            .collect()
    }

    /// The rows of the commands the agent moved to the background that
    /// termide still runs, each worded as its block's headline.
    fn background_rows(&self, width: u16) -> Vec<StripRow> {
        let mut calls = self.runtime.background_calls();
        // Newest first: the rows left out are the oldest.
        calls.sort_by_key(|background| background.elapsed);
        calls
            .into_iter()
            .filter_map(|background| {
                let index = self.transcript.index_of_call(&background.call.id)?;
                let head = transcript::call_headline(&background.call, width, &self.colors);
                let text = |span: Option<&Span>| {
                    span.map(|s| s.content.trim().to_string())
                        .unwrap_or_default()
                };
                let body: String = head.iter().skip(2).map(|s| s.content.as_ref()).collect();
                let mut row = StripRow::new(
                    &text(head.first()),
                    text(head.get(1)),
                    body.trim().to_string(),
                    StripTarget::Background(index),
                )
                .stoppable();
                row.time = Some(u32::try_from(background.elapsed.as_millis()).unwrap_or(u32::MAX));
                Some(row)
            })
            .take(STRIP_GROUP_ROWS)
            .collect()
    }

    /// The strip's lines `width` cells wide: a dim dashed rule, then its
    /// rows. Empty when nothing holds.
    #[cfg(test)]
    pub(crate) fn state_lines(&mut self, width: u16) -> Vec<Line<'static>> {
        let rows = self.strip_rows(width);
        self.strip_with_rule(&rows, width).0
    }

    /// The strip's lines: its rule, titled with the checklist's name and
    /// progress when the list heads the strip, then its rows, the checklist
    /// set apart from the rows after it by a dashed rule. With them, the
    /// line each row is drawn on, for a click on it.
    pub(crate) fn strip_with_rule(
        &self,
        rows: &[StripRow],
        width: u16,
    ) -> (Vec<Line<'static>>, Vec<usize>) {
        if rows.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let rule = if self.checklist.is_empty() {
            transcript::separator(width, &self.colors)
        } else {
            let done = self
                .checklist
                .iter()
                .filter(|item| item.status == ChecklistStatus::Done)
                .count();
            checklist_rule(
                termide_i18n::t().agent_strip_checklist(),
                done,
                self.checklist.len(),
                width,
                &self.colors,
            )
        };
        let steps = rows
            .iter()
            .take_while(|row| row.target == StripTarget::Checklist)
            .count();
        let mut lines = vec![rule];
        let mut at = Vec::with_capacity(rows.len());
        for (i, line) in strip_lines(rows, width, &self.colors)
            .into_iter()
            .enumerate()
        {
            if i == steps && steps > 0 {
                lines.push(dashed_rule(width, &self.colors));
            }
            at.push(lines.len());
            lines.push(line);
        }
        (lines, at)
    }

    /// Ask before stopping the subagent the `start_session` call `call` handed over.
    fn ask_stop_task(&self, call: &str) -> PanelEvent {
        crate::live::ask_stop(
            self.panel_id,
            call,
            format!("{}{call}", crate::STOP_TASK_ACTION),
        )
    }

    /// Ask before stopping the command in the background of call `call`,
    /// named as its row names it.
    fn ask_stop_command(&self, call: &ToolCall) -> PanelEvent {
        let head = transcript::call_headline(call, STOP_NAME_WIDTH, &self.colors);
        let named: String = head.iter().skip(2).map(|s| s.content.as_ref()).collect();
        PanelEvent::ShowConfirm {
            message: termide_i18n::t().agent_stop_command_confirm_fmt(named.trim()),
            on_confirm: termide_core::ConfirmAction::Custom(format!(
                "{}{}",
                crate::STOP_CALL_ACTION,
                call.id
            )),
        }
    }

    /// A click on the strip's row `target`, on its `✕` when `on_stop`.
    pub(crate) fn click_strip(&mut self, target: StripTarget, on_stop: bool) -> Vec<PanelEvent> {
        let select = |panel: &mut Self, index: usize| {
            panel.chat_focus = true;
            panel.follow = false;
            panel.selected = index;
            panel.scroll_selected_into_view();
        };
        match target {
            // The whole row withdraws a pause asked for, as it always has.
            StripTarget::Pause => self.cancel_pause(),
            StripTarget::RetryWait if on_stop => self.cancel_retry_wait(),
            // `✕` stops a goal or loop, as `/goal stop` and `/loop stop` do;
            // elsewhere on the row its latest run comes into view.
            StripTarget::Autorun(kind) if on_stop => {
                match kind {
                    Autorun::Goal => self.stop_goal(),
                    Autorun::Loop => self.stop_loop(),
                }
                self.settle_restored();
            }
            StripTarget::Autorun(kind) => {
                if let Some(index) = self.autorun_block(kind) {
                    select(self, index);
                }
            }
            // `✕` stops a running subagent, once confirmed; elsewhere on
            // the row its block is selected and a view of it shown.
            StripTarget::Task(index) if on_stop => {
                if let Some(transcript::Item::Tool { call, .. }) =
                    self.transcript.items().get(index)
                {
                    return vec![self.ask_stop_task(&call.id)];
                }
            }
            StripTarget::Task(index) => {
                select(self, index);
                let mut events = vec![PanelEvent::NeedsRedraw];
                if let Some(transcript::Item::Tool { call, .. }) =
                    self.transcript.items().get(index)
                {
                    events.push(PanelEvent::FocusDelegate {
                        panel: self.panel_id,
                        call: call.id.clone(),
                    });
                }
                return events;
            }
            // `✕` stops a task handed over in the background, once
            // confirmed; elsewhere on the row a view of it is shown.
            StripTarget::Delegate(index) => {
                let Some(call) = self.strip_delegates.get(index).cloned() else {
                    return vec![PanelEvent::NeedsRedraw];
                };
                if on_stop {
                    return vec![self.ask_stop_task(&call)];
                }
                return vec![
                    PanelEvent::NeedsRedraw,
                    PanelEvent::FocusDelegate {
                        panel: self.panel_id,
                        call,
                    },
                ];
            }
            // A delegate parked at a limit: `✕` gives the task up, once
            // confirmed; elsewhere on the row its session opens, where it
            // stands paused. Going again now is the card's, or the panel
            // moving to another connection.
            StripTarget::Parked(index) => {
                let Some(call) = self.strip_parked.get(index).cloned() else {
                    return vec![PanelEvent::NeedsRedraw];
                };
                let parked = crate::live::parked_of(self.panel_id)
                    .into_iter()
                    .find(|p| p.call == call);
                let Some(parked) = parked else {
                    return vec![PanelEvent::NeedsRedraw];
                };
                if on_stop {
                    return vec![PanelEvent::ShowConfirm {
                        message: termide_i18n::t().agent_stop_task_confirm_fmt(&parked.agent),
                        on_confirm: termide_core::ConfirmAction::Custom(format!(
                            "{}{}",
                            crate::GIVE_UP_PARKED_ACTION,
                            parked.call
                        )),
                    }];
                }
                return match parked.session {
                    Some(session) => vec![PanelEvent::OpenAgentSession(session)],
                    None => vec![PanelEvent::NeedsRedraw],
                };
            }
            // A delegated task left unfinished: its session, where the card
            // asks there to carry it on.
            StripTarget::DelegateSession(index) => {
                let Some(delegate) = self.restored_delegates.get(index).cloned() else {
                    return vec![PanelEvent::NeedsRedraw];
                };
                return vec![
                    PanelEvent::NeedsRedraw,
                    PanelEvent::ViewUnfinishedDelegate {
                        panel: self.panel_id,
                        delegate: delegate.restart(),
                    },
                ];
            }
            // `✕` stops a command in the background, once confirmed.
            StripTarget::Background(index) if on_stop => {
                if let Some(transcript::Item::Tool { call, .. }) =
                    self.transcript.items().get(index)
                {
                    return vec![self.ask_stop_command(call)];
                }
            }
            StripTarget::Background(index) => select(self, index),
            // `✕` closes a terminal, once confirmed; elsewhere on the row it
            // opens in a panel, and closing that panel hands it back.
            StripTarget::Terminal(index) => {
                let (Some(entry), Some(session)) =
                    (self.terminal_list.get(index), self.session.as_ref())
                else {
                    return vec![PanelEvent::NeedsRedraw];
                };
                if on_stop {
                    return vec![PanelEvent::ShowConfirm {
                        message: termide_i18n::t().agent_close_terminal_confirm_fmt(&entry.name),
                        on_confirm: termide_core::ConfirmAction::Custom(format!(
                            "{}{}",
                            crate::CLOSE_TERMINAL_ACTION,
                            entry.name
                        )),
                    }];
                }
                return vec![PanelEvent::OpenAgentTerminal {
                    session: session.id().to_string(),
                    name: entry.name.clone(),
                }];
            }
            // `✕` takes the queue back into the input, as `↑` does: it goes
            // as one message, so it comes back whole; a recalled request in
            // the input counts as typed.
            StripTarget::Queued if on_stop => {
                self.history_pos = None;
                if self.unqueue() {
                    self.show_prompt();
                    self.chat_focus = false;
                }
            }
            // `+N` shows the subagents left out, `▴` folds them back.
            StripTarget::MoreTasks => self.strip_tasks_open = !self.strip_tasks_open,
            StripTarget::RetryWait
            | StripTarget::Queued
            | StripTarget::Checklist
            | StripTarget::More => {}
        }
        vec![PanelEvent::NeedsRedraw]
    }
}
