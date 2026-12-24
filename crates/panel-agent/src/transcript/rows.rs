//! The rows the transcript draws: an item's headline, body, tool output
//! and cards, as styled lines for a width.

use termide_richtext::Join;

use super::*;

/// Display width of `s`, honouring wide and emoji cells.
pub(super) fn width_of(s: &str) -> usize {
    termide_ui::str_display_width(s)
}

/// A right-aligned meta line: `spans` pushed to the right edge (one column
/// short of the scrollbar gutter), the rest padded with spaces.
pub(crate) fn right_meta(width: u16, spans: Vec<Span<'static>>) -> Line<'static> {
    let content: usize = spans.iter().map(|s| width_of(&s.content)).sum();
    let pad = (width as usize).saturating_sub(content + 1);
    let mut out = Vec::with_capacity(spans.len() + 1);
    out.push(Span::raw(" ".repeat(pad)));
    out.extend(spans);
    Line::from(out)
}

/// A dim dashed rule drawn above a block to set it apart from the one before.
pub(crate) fn separator(width: u16, colors: &ThemeColors) -> Line<'static> {
    Line::styled(
        "╌".repeat(width.saturating_sub(1) as usize),
        Style::default().fg(colors.disabled),
    )
}

/// The prefill (`⏫`) and generation (`✍️`) indicator lines: each phase's
/// duration, tokens and average speed. Shown on whichever block owns the turn's
/// cost — the reasoning block, or the answer when a turn does not reason.
pub(super) fn cost_lines(width: u16, cost: &Cost, colors: &ThemeColors) -> Vec<Line<'static>> {
    let dim = Style::default().fg(colors.disabled);
    vec![
        right_meta(
            width,
            vec![Span::styled(
                format!(
                    "⏫ {} (↑{}, {})",
                    fmt_dur(cost.prefill_ms),
                    crate::format_tokens(cost.input),
                    fmt_speed(cost.input, cost.prefill_ms)
                ),
                dim,
            )],
        ),
        right_meta(
            width,
            vec![Span::styled(
                format!(
                    "✍\u{fe0f} {} (↓{}, {})",
                    fmt_dur(cost.gen_ms),
                    crate::format_tokens(cost.output),
                    fmt_speed(cost.output, cost.gen_ms)
                ),
                dim,
            )],
        ),
    ]
}

/// The wall-clock time + status meta, shown on the user's message and the
/// final answer (the two `›` message blocks): at the right end of the text's
/// last row when it fits there, else on a row of its own.
pub(super) fn push_time_meta(
    lines: &mut Vec<Line<'static>>,
    width: u16,
    at: &str,
    ok: bool,
    color: ratatui::style::Color,
    colors: &ThemeColors,
) {
    let meta = vec![
        Span::styled(format!("{at} "), Style::default().fg(color)),
        status_span(ok, colors),
    ];
    let meta_w: usize = meta.iter().map(|s| width_of(&s.content)).sum();
    if let Some(last) = lines.last_mut() {
        let used: usize = last.spans.iter().map(|s| width_of(&s.content)).sum();
        // A space before the meta and the scrollbar gutter after it.
        if used > 0 && used + 1 + meta_w < width as usize {
            let pad = width as usize - used - meta_w - 1;
            last.spans.push(Span::raw(" ".repeat(pad)));
            last.spans.extend(meta);
            return;
        }
    }
    lines.push(right_meta(width, meta));
}

/// What a subagent spent, as the session's totals show tokens.
pub(super) fn spent_label(spent: &termide_agent_core::Usage) -> String {
    crate::token_label(spent.uncached(), spent.cache_read, spent.output)
}

/// The error an answer shows under it: an answer the user stopped says it
/// was cancelled, in the user's language, rather than the provider's
/// `aborted`; any other failure shows its own message.
pub(crate) fn shown_error(assistant: &termide_agent_core::AssistantMessage) -> Option<String> {
    if assistant.stop_reason == termide_agent_core::StopReason::Aborted {
        return Some(termide_i18n::t().agent_run_cancelled().to_string());
    }
    assistant.error_message.clone()
}

/// A duration in ms as every timer shows it (see [`termide_i18n::duration`]).
pub(crate) fn fmt_dur(ms: u32) -> String {
    termide_i18n::duration(std::time::Duration::from_millis(u64::from(ms)))
}

/// Average token throughput for a phase, localized (e.g. `88 tok/s`).
pub(crate) fn fmt_speed(tokens: u64, ms: u32) -> String {
    let t = termide_i18n::t();
    let secs = (ms as f32 / 1000.0).max(0.001);
    let rate = (tokens as f32 / secs).round() as u64;
    format!(
        "{} {}",
        crate::format_tokens(rate),
        t.agent_unit_tok_per_sec()
    )
}

/// Reasoning with the `**` taken off a line that is bold as a whole: Codex
/// and Gemini CLI head each thought with its subject so (`**Reading the
/// report**`), which the plain reasoning block would otherwise show as typed.
pub(super) fn without_heading_marks(text: &str) -> std::borrow::Cow<'_, str> {
    let heading = |line: &str| {
        let line = line.trim();
        line.len() > 4
            && line.starts_with("**")
            && line.ends_with("**")
            && !line[2..line.len() - 2].contains("**")
    };
    if !text.lines().any(heading) {
        return text.into();
    }
    text.lines()
        .map(|line| {
            if heading(line) {
                line.trim().trim_start_matches("**").trim_end_matches("**")
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        .into()
}

/// Wrap plain text to `width` with a single style, using the rich-text builder
/// so long lines fold instead of being clipped at draw time. Each line of
/// `text` starts a row of its own and a blank line stays blank, so the text
/// keeps the shape it was written in rather than reflowing into one paragraph.
pub(super) fn wrap_plain(
    text: &str,
    width: u16,
    style: Style,
    colors: &ThemeColors,
    is_light: bool,
) -> (Vec<Line<'static>>, Vec<RowCopy>) {
    let mut builder = Builder::new(width, colors, is_light);
    builder.push_style(style);
    for line in text.lines() {
        if line.trim().is_empty() {
            builder.blank();
        } else {
            builder.text(line);
            builder.hard_break();
        }
    }
    builder.pop_style();
    builder.end_paragraph();
    let body = builder.finish();
    (body.lines, body.copy)
}

/// Note on `marks` that the rows `body` wrapped its lines onto carry on the
/// rows above them, so a copy and a search read each line whole: `body` is
/// drawn from row `at`, behind `indent` columns.
fn mark_wraps(marks: &mut Marks, at: usize, indent: usize, body: &[RowCopy]) {
    let wraps = body
        .iter()
        .enumerate()
        .filter(|(_, row)| row.join != Join::Break);
    marks.copy.extend(wraps.map(|(i, row)| {
        let lead = row.lead + indent as u16;
        (at + i, RowCopy { lead, ..*row })
    }));
}

/// How the row after `row` — one [`wrap_row`] cut — carries it on. The space
/// it was cut after is lost where the row is trimmed or padded, so there it
/// is put back.
fn join_after(row: &str) -> Join {
    if row.ends_with(' ') {
        Join::Space
    } else {
        Join::Glued
    }
}

/// The user's own text after `lead` (the `›` mark, or an indent), keeping its
/// line breaks: [`wrap_plain`] two columns narrower, with continuation rows
/// indented under the text. Blank rows stay empty.
pub(super) fn prompt_rows(
    text: &str,
    lead: Span<'static>,
    width: u16,
    style: Style,
    colors: &ThemeColors,
    is_light: bool,
) -> (Vec<Line<'static>>, Vec<RowCopy>) {
    let (mut rows, copy) = wrap_plain(text, width.saturating_sub(2), style, colors, is_light);
    for (i, row) in rows.iter_mut().enumerate() {
        if i == 0 {
            row.spans.insert(0, lead.clone());
        } else if !row.spans.is_empty() {
            row.spans.insert(0, Span::raw("  "));
        }
    }
    (rows, copy)
}

/// The `✓`/`✗` status glyph for a finished block.
pub(super) fn status_span(ok: bool, colors: &ThemeColors) -> Span<'static> {
    if ok {
        Span::styled("✓", Style::default().fg(colors.success))
    } else {
        Span::styled("✗", Style::default().fg(colors.error))
    }
}

/// Fill each line's full width with `bg` (used for the user message's faint
/// background), so the tint covers the whole row, not just the text.
pub(super) fn fill_bg(lines: &mut [Line<'static>], width: u16, bg: ratatui::style::Color) {
    for line in lines.iter_mut() {
        let w: usize = line.spans.iter().map(|s| width_of(&s.content)).sum();
        for span in &mut line.spans {
            span.style = span.style.bg(bg);
        }
        let pad = (width as usize).saturating_sub(w);
        if pad > 0 {
            line.spans
                .push(Span::styled(" ".repeat(pad), Style::default().bg(bg)));
        }
    }
}

/// The command of a shell call, whose headline wraps and folds instead of
/// being a single clipped line. A `suggest_command` offer counts: `[Run]`
/// sends it through the same shell, its output coming back as the call's.
pub(super) fn shell_command(call: &ToolCall) -> Option<String> {
    matches!(call.name.as_str(), "shell" | "suggest_command").then(|| {
        call.arguments
            .get("command")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .replace('\t', "    ")
    })
}

/// The color of a tool call's type glyph and action: the accent while it
/// runs, then success or error by how it ended. Only the prefix carries it;
/// the subject keeps its own style.
pub(super) fn tool_state_color(
    running: bool,
    ok: bool,
    colors: &ThemeColors,
) -> ratatui::style::Color {
    if running {
        colors.info
    } else if ok {
        colors.success
    } else {
        colors.error
    }
}

/// A shell call's type glyph and its localized action, in the call's state
/// color: `$ Running `, or `$ Suggesting ` for a command offered for the user
/// to run.
pub(super) fn shell_prefix(call: &ToolCall, state: ratatui::style::Color) -> Vec<Span<'static>> {
    let t = termide_i18n::t();
    let verb = if call.name == "suggest_command" {
        t.agent_tool_suggest()
    } else {
        t.agent_tool_shell()
    };
    let accent = Style::default().fg(state);
    vec![
        Span::styled("$ ", accent),
        Span::styled(format!("{verb} "), accent),
    ]
}

/// A call's headline on one row, as its folded block opens it: the type
/// glyph and action in the running accent, then the subject (a shell call's
/// first command line).
pub(crate) fn call_headline(
    call: &ToolCall,
    width: u16,
    colors: &ThemeColors,
) -> Vec<Span<'static>> {
    match shell_command(call) {
        Some(command) => {
            let mut head = shell_prefix(call, colors.info);
            let first = command.lines().next().unwrap_or("").to_string();
            head.push(Span::styled(first, Style::default().fg(colors.disabled)));
            head
        }
        None => tool_headline(call, None, width, colors.info, colors),
    }
}

/// The `$ <command>` headline of an unfolded shell call, the fold `marker`
/// (if any) after the `$`, each command line wrapped under the command rather
/// than clipped.
pub(super) fn command_lines(
    call: &ToolCall,
    command: &str,
    marker: Option<Span<'static>>,
    width: u16,
    state: ratatui::style::Color,
    colors: &ThemeColors,
    marks: &mut Marks,
) -> Vec<Line<'static>> {
    let dim = Style::default().fg(colors.disabled);
    let mut prefix = shell_prefix(call, state);
    prefix.extend(marker);
    let indent: usize = prefix.iter().map(|s| width_of(&s.content)).sum();
    let avail = (width as usize).saturating_sub(indent);
    let all: Vec<&str> = command.lines().collect();
    let mut prefix = Some(prefix);
    let mut lines = Vec::new();
    let mut push_rows = |line: &str, lines: &mut Vec<Line<'static>>| {
        for (i, row) in wrap_row(line, avail).into_iter().enumerate() {
            if i > 0 {
                marks.carry_on(lines.len(), indent, Join::Glued);
            }
            let mut spans = prefix
                .take()
                .unwrap_or_else(|| vec![Span::raw(" ".repeat(indent))]);
            spans.push(Span::styled(row, dim));
            lines.push(Line::from(spans));
        }
    };
    if all.is_empty() {
        push_rows("", &mut lines);
    }
    for line in &all {
        push_rows(line, &mut lines);
    }
    lines
}

/// `spans` cut to at most `max` display columns, the last kept one ending in
/// `…` when anything was dropped.
pub(super) fn truncate_spans(spans: Vec<Span<'static>>, max: usize) -> Vec<Span<'static>> {
    let total: usize = spans.iter().map(|s| width_of(&s.content)).sum();
    if total <= max {
        return spans;
    }
    let mut room = max.saturating_sub(1);
    let mut out = Vec::new();
    for span in spans {
        let w = width_of(&span.content);
        if w <= room {
            room -= w;
            out.push(span);
            continue;
        }
        let cut = termide_ui::path_utils::truncate_to_width_str(&span.content, room).to_string();
        out.push(Span::styled(format!("{cut}…"), span.style));
        break;
    }
    out
}

/// A headline row with a right-aligned `meta` at its end. When both do not fit
/// the width, `clip` cuts the headline to make room, as a folded tool call's
/// single line does; otherwise the meta drops to a row of its own. A row too
/// narrow to leave a useful headline beside the meta also gives it its own.
pub(super) fn row_with_meta(
    head: Vec<Span<'static>>,
    meta: Vec<Span<'static>>,
    clip: bool,
    width: u16,
) -> Vec<Line<'static>> {
    /// Columns of headline worth keeping beside the meta when clipping.
    const MIN_HEAD: usize = 12;
    let width = width as usize;
    let head_w: usize = head.iter().map(|s| width_of(&s.content)).sum();
    let meta_w: usize = meta.iter().map(|s| width_of(&s.content)).sum();
    // One space between the two and the scrollbar gutter at the edge.
    let room = width.saturating_sub(meta_w + 2);
    if meta.is_empty() {
        let head = if clip {
            truncate_spans(head, width.saturating_sub(1))
        } else {
            head
        };
        return vec![Line::from(head)];
    }
    if head_w <= room || (clip && room >= MIN_HEAD) {
        let mut spans = truncate_spans(head, room);
        let used: usize = spans.iter().map(|s| width_of(&s.content)).sum();
        spans.push(Span::raw(
            " ".repeat(width.saturating_sub(used + meta_w + 1)),
        ));
        spans.extend(meta);
        return vec![Line::from(spans)];
    }
    let head = if clip {
        truncate_spans(head, width.saturating_sub(1))
    } else {
        head
    };
    vec![Line::from(head), right_meta(width as u16, meta)]
}

/// A tool headline whose subject (its last span) wraps under the prefix — the
/// glyph, the action and the fold marker — instead of being clipped, with
/// `meta` at the last row's end when it fits there, else on a row of its own.
/// A row too narrow to leave a useful subject beside the prefix clips it.
/// Each subject row's `(row, start, end)` columns go to `subject_rows`.
pub(super) fn wrapped_row_with_meta(
    mut head: Vec<Span<'static>>,
    meta: Vec<Span<'static>>,
    width: u16,
    subject_rows: &mut Vec<(usize, usize, usize)>,
    marks: &mut Marks,
) -> Vec<Line<'static>> {
    /// Columns of subject worth wrapping into; narrower, the headline clips.
    const MIN_SUBJECT: usize = 12;
    let Some(subject) = head.pop() else {
        return row_with_meta(head, meta, true, width);
    };
    let indent: usize = head.iter().map(|s| width_of(&s.content)).sum();
    // The scrollbar gutter at the edge.
    let avail = (width as usize).saturating_sub(indent + 1);
    if avail < MIN_SUBJECT {
        let end = (indent + width_of(&subject.content)).min(width as usize);
        subject_rows.push((0, indent, end));
        head.push(subject);
        return row_with_meta(head, meta, true, width);
    }
    let mut prefix = Some(head);
    let mut join = Join::Glued;
    let mut lines: Vec<Line<'static>> = wrap_row(&subject.content, avail)
        .into_iter()
        .enumerate()
        .map(|(i, row)| {
            let mut spans = prefix
                .take()
                .unwrap_or_else(|| vec![Span::raw(" ".repeat(indent))]);
            if i > 0 {
                marks.carry_on(i, indent, join);
            }
            join = join_after(&row);
            let row = row.trim_end().to_string();
            subject_rows.push((i, indent, indent + width_of(&row)));
            spans.push(Span::styled(row, subject.style));
            Line::from(spans)
        })
        .collect();
    if !meta.is_empty() {
        let last = lines.pop().unwrap_or_default();
        lines.extend(row_with_meta(last.spans, meta, false, width));
    }
    lines
}

/// What a tool call's headline subject links to: the file a read, write or
/// edit touched, the page a fetch loaded, the file a debug breakpoint or
/// launch names.
pub(super) fn headline_href(call: &ToolCall) -> Option<String> {
    let key = match call.name.as_str() {
        "read" | "write" | "edit" => "path",
        "fetch" => "url",
        // A launch by command names no file, and links nothing.
        "debug" if call.arguments.get("command").is_none() => "file",
        _ => return None,
    };
    let href = call.arguments.get(key)?.as_str()?.trim();
    (!href.is_empty()).then(|| href.to_string())
}

/// The [`RowLink::id`] of an artifact card's link: a plain click on the
/// card follows it, where any other link takes Ctrl.
pub(crate) const CARD_LINK: usize = usize::MAX;

/// What kind of artifact the file a call wrote is, by its extension: one
/// termide renders in a viewer of its own — `HTML`, `Markdown` or
/// `Mermaid`. A failed write made none.
pub(super) fn artifact_kind(
    call: &ToolCall,
    result: Option<&ToolResultMessage>,
) -> Option<&'static str> {
    if call.name != "write" || result.is_none_or(|result| result.is_error) {
        return None;
    }
    let path = call.arguments.get("path")?.as_str()?;
    let ext = std::path::Path::new(path.trim())
        .extension()?
        .to_str()?
        .to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => Some("HTML"),
        "md" | "markdown" => Some("Markdown"),
        "mmd" | "mermaid" => Some("Mermaid"),
        _ => None,
    }
}

/// The file item `item` made that opens in a viewer of its own (see
/// [`artifact_kind`]), as the call gave its path.
pub(crate) fn artifact_path(item: &Item) -> Option<String> {
    match item {
        Item::Tool { call, result, .. } => {
            artifact_kind(call, result.as_ref())?;
            headline_href(call)
        }
        _ => None,
    }
}

/// The one-row card under the headline of a call that wrote an artifact,
/// `Open in HTML ↗`, linked to the file; pushed onto `lines`. It stands under
/// the headline's path, at `indent`, or at the body's indent when it would
/// not fit there.
pub(super) fn push_artifact_card(
    call: &ToolCall,
    result: Option<&ToolResultMessage>,
    indent: usize,
    width: u16,
    colors: &ThemeColors,
    lines: &mut Vec<Line<'static>>,
    marks: &mut Marks,
) {
    let (Some(kind), Some(href)) = (artifact_kind(call, result), headline_href(call)) else {
        return;
    };
    // Dim, as a link reads beside text; the arrow after it, so the card does
    // not open with a glyph off the blocks' glyph column.
    let dim = Style::default().fg(colors.disabled);
    let label = vec![
        Span::styled(
            termide_i18n::t().agent_open_artifact_fmt(kind),
            dim.add_modifier(Modifier::UNDERLINED),
        ),
        Span::styled(" ↗", dim),
    ];
    let label_width: usize = label.iter().map(|s| width_of(&s.content)).sum();
    // The scrollbar gutter stays free.
    let room = usize::from(width).saturating_sub(1);
    let indent = if indent + label_width <= room {
        indent
    } else {
        2
    };
    let label = truncate_spans(label, room.saturating_sub(indent));
    let end = indent + label.iter().map(|s| width_of(&s.content)).sum::<usize>();
    marks.links.push(RowLink {
        line: lines.len(),
        start: indent,
        end,
        href,
        id: CARD_LINK,
    });
    let mut spans = vec![Span::raw(" ".repeat(indent))];
    spans.extend(label);
    lines.push(Line::from(spans));
}

/// The links of a tool headline: its subject's rows, when the subject is a
/// path or a URL.
pub(super) fn headline_links(
    call: &ToolCall,
    subject_rows: Vec<(usize, usize, usize)>,
) -> Vec<RowLink> {
    let Some(href) = headline_href(call) else {
        return Vec::new();
    };
    subject_rows
        .into_iter()
        .filter(|(_, start, end)| start < end)
        .map(|(line, start, end)| RowLink {
            line,
            start,
            end,
            href: href.clone(),
            id: 0,
        })
        .collect()
}

/// Split `line` into rows no wider than `width` columns, breaking after the
/// last space in reach and mid-word only when a row has none. Spaces are kept,
/// so a command reads exactly as it was run.
pub(super) fn wrap_row(line: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut rows = Vec::new();
    let mut row = String::new();
    let mut row_w = 0;
    // Byte offset just past the row's last space, where a break is clean.
    let mut last_space: Option<usize> = None;
    for ch in line.chars() {
        let cw = width_of(ch.encode_utf8(&mut [0; 4]));
        if row_w + cw > width && !row.is_empty() {
            let rest = last_space.map_or_else(String::new, |cut| row.split_off(cut));
            rows.push(std::mem::replace(&mut row, rest));
            row_w = width_of(&row);
            last_space = None;
        }
        row.push(ch);
        row_w += cw;
        if ch == ' ' {
            last_space = Some(row.len());
        }
    }
    rows.push(row);
    rows
}

/// How a line of an edit's result is painted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DiffKind {
    /// The summary sentence before the diff.
    Summary,
    /// A `---`/`+++` file header.
    File,
    /// A `@@` hunk header or a `\ No newline` note.
    Hunk,
    Added,
    Removed,
    Context,
}

/// Classify every line of an edit's result. A `---`/`+++` line is a file
/// header only before the first hunk; inside one it is a removed or added line
/// whose text happens to start with dashes or pluses.
pub(super) fn diff_kinds(lines: &[&str]) -> Vec<DiffKind> {
    let mut in_diff = false;
    let mut in_hunk = false;
    lines
        .iter()
        .map(|line| {
            if line.starts_with("@@") {
                in_diff = true;
                in_hunk = true;
                return DiffKind::Hunk;
            }
            if !in_hunk && (line.starts_with("--- ") || line.starts_with("+++ ")) {
                in_diff = true;
                return DiffKind::File;
            }
            if !in_hunk {
                return if in_diff {
                    DiffKind::File
                } else {
                    DiffKind::Summary
                };
            }
            match line.as_bytes().first() {
                Some(b'+') => DiffKind::Added,
                Some(b'-') => DiffKind::Removed,
                Some(b'\\') => DiffKind::Hunk,
                _ => DiffKind::Context,
            }
        })
        .collect()
}

/// What an edit's block shows in place of the tool's text, drawn from the
/// result's details (for the UI, never the model): the hunks of the full diff
/// — the headline already names the file, so the summary and the `---`/`+++`
/// header are left to Copy and Open — and the added/removed line counts for
/// the headline. `None` without details (a failed edit), so the text shows.
pub(super) struct EditView {
    hunks: String,
    added: usize,
    removed: usize,
    /// The match was not exact (whitespace differed), worth a note.
    loose: bool,
}

pub(super) fn edit_view(result: &ToolResultMessage) -> Option<EditView> {
    let details = result.details.as_ref()?;
    let diff = details.get("diff")?.as_str()?;
    let start = diff
        .find("\n@@")
        .map(|i| i + 1)
        .or_else(|| diff.starts_with("@@").then_some(0))?;
    let hunks = diff[start..].trim_end().to_string();
    let (mut added, mut removed) = (0, 0);
    for line in hunks.lines() {
        match line.as_bytes().first() {
            Some(b'+') => added += 1,
            Some(b'-') => removed += 1,
            _ => {}
        }
    }
    let loose = details
        .get("strategy")
        .and_then(|v| v.as_str())
        .is_some_and(|s| !s.is_empty());
    Some(EditView {
        hunks,
        added,
        removed,
        loose,
    })
}

/// Tab stop of tool output, the one code blocks use.
const OUTPUT_TAB: usize = 4;

/// One indented line of tool output, wrapped to `width` under its indent:
/// dim, or — for an edit's diff — colored the way the git diff panel colors
/// it, an added or removed line tinted across each of its rows.
pub(super) fn output_lines(
    line: &str,
    kind: Option<DiffKind>,
    width: u16,
    colors: &ThemeColors,
    lines: &mut Vec<Line<'static>>,
    marks: &mut Marks,
) {
    let style = match kind {
        None | Some(DiffKind::Summary | DiffKind::Hunk) => Style::default().fg(colors.disabled),
        Some(DiffKind::File) => Style::default().fg(colors.info),
        Some(DiffKind::Context) => Style::default().fg(colors.fg),
        Some(DiffKind::Added) => Style::default()
            .fg(colors.success)
            .bg(termide_ui::diff_line_bg(colors.success, colors.bg)),
        Some(DiffKind::Removed) => Style::default()
            .fg(colors.error)
            .bg(termide_ui::diff_line_bg(colors.error, colors.bg)),
    };
    let room = (width as usize).saturating_sub(2);
    let painted = style.bg.is_some();
    let mut join = Join::Glued;
    for (i, row) in wrap_row(line, room).into_iter().enumerate() {
        if i > 0 {
            marks.carry_on(lines.len(), 2, join);
        }
        if painted {
            join = join_after(&row);
        }
        let pad = room.saturating_sub(width_of(&row));
        let mut spans = vec![Span::raw("  "), Span::styled(row, style)];
        if painted {
            spans.push(Span::styled(" ".repeat(pad), style));
        }
        lines.push(Line::from(spans));
    }
}

/// One line of prose tool output, dim and indented like [`output_lines`] but
/// wrapped to `width`; a `- ` list item continues under its text.
pub(super) fn prose_output_lines(
    line: &str,
    width: u16,
    colors: &ThemeColors,
    out: &mut Vec<Line<'static>>,
    marks: &mut Marks,
) {
    let style = Style::default().fg(colors.disabled);
    let hang = if line.starts_with("- ") { 4 } else { 2 };
    let first = (width as usize).saturating_sub(2);
    let rest = (width as usize).saturating_sub(hang);
    let mut rows = wrap_row(line, first).into_iter();
    if let Some(row) = rows.next() {
        out.push(Line::from(vec![Span::raw("  "), Span::styled(row, style)]));
    }
    // Continuations re-wrap to the narrower room left by the hanging indent.
    let tail: String = rows.collect();
    if !tail.is_empty() {
        for row in wrap_row(&tail, rest) {
            marks.carry_on(out.len(), hang, Join::Glued);
            out.push(Line::from(vec![
                Span::raw(" ".repeat(hang)),
                Span::styled(row, style),
            ]));
        }
    }
}

/// The line that says who decided a call, or `None` when the rules allowed
/// it without asking anyone — the common case, left unsaid.
pub(super) fn permission_text(note: &PermissionNote) -> Option<String> {
    let t = termide_i18n::t();
    let text = match (note.by, note.allowed) {
        (DecidedBy::Rules, true) => return None,
        (DecidedBy::Rules, false) => t.agent_perm_note_rules_denied().to_string(),
        (DecidedBy::Plan, _) => t.agent_perm_note_plan().to_string(),
        (DecidedBy::Hook, true) => t.agent_perm_note_hook_allowed().to_string(),
        (DecidedBy::Hook, false) => t.agent_perm_note_hook_denied().to_string(),
        (DecidedBy::Reviewer, true) => t.agent_perm_note_reviewer_allowed_fmt(&note.reason),
        (DecidedBy::Reviewer, false) => t.agent_perm_note_reviewer_blocked_fmt(&note.reason),
        (DecidedBy::Unattended, _) => t.agent_perm_note_unattended().to_string(),
        (DecidedBy::User, true) => match note.lasting {
            Some(Lasting::Session) => t.agent_perm_note_user_session().to_string(),
            Some(Lasting::Project) => t.agent_perm_note_user_project().to_string(),
            Some(Lasting::Global) => t.agent_perm_note_user_global().to_string(),
            _ => t.agent_perm_note_user_once().to_string(),
        },
        (DecidedBy::User, false) if !note.reason.is_empty() => {
            t.agent_perm_note_user_denied_reason_fmt(&note.reason)
        }
        (DecidedBy::User, false) => match note.lasting {
            Some(Lasting::Session) => t.agent_perm_note_user_denied_session().to_string(),
            _ => t.agent_perm_note_user_denied().to_string(),
        },
    };
    let glyph = if note.allowed { "✓" } else { "✗" };
    Some(format!("{glyph} {text}"))
}

/// The first line of a non-shell tool call (a shell's is [`command_lines`]):
/// a type glyph, a localized action and its subject for the file, web, skill,
/// task and MCP tools, else the tool name and a summary. The fold `marker`, if
/// any, follows the action or the name.
pub(super) fn tool_headline(
    call: &ToolCall,
    marker: Option<Span<'static>>,
    width: u16,
    state: ratatui::style::Color,
    colors: &ThemeColors,
) -> Vec<Span<'static>> {
    let t = termide_i18n::t();
    let fg = Style::default().fg(colors.fg);
    let arg = |key: &str| {
        call.arguments
            .get(key)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    // A tool opens with its type glyph like every block — `<` read and `>`
    // write, as a shell redirects, `±` for an edit's diff, `↓` for a page
    // fetched, `?` for a search, `/` for a skill as it is typed by hand, `&`
    // for any exchange with another agent — a task, a message to or from a
    // panel, the panels listed — as a shell backgrounds a job, `*` for an MCP
    // tool, `¿` for a question to the user, `◎` and `↺` for a goal and a loop
    // offered to the user — then its localized action in the same state color
    // and its subject.
    let accent = Style::default().fg(state);
    let styled_action = |glyph: &str, verb: &str, subject: String, style: Style| {
        let mut spans = vec![
            Span::styled(format!("{glyph} "), accent),
            Span::styled(format!("{verb} "), accent),
        ];
        spans.extend(marker.clone());
        spans.push(Span::styled(subject, style));
        spans
    };
    let action = |glyph: &str, verb: &str, subject: String| styled_action(glyph, verb, subject, fg);
    let with_args = |head: String, args: &str| {
        if args.is_empty() {
            head
        } else {
            format!("{head} {args}")
        }
    };
    match call.name.as_str() {
        "read" => action("<", t.agent_tool_read(), arg("path")),
        "write" => action(">", t.agent_tool_write(), arg("path")),
        "edit" => action("±", t.agent_tool_edit(), arg("path")),
        // A fetched URL is dim, as a link reads beside its text; Ctrl+click
        // opens it in the browser.
        "fetch" => styled_action(
            "↓",
            t.agent_tool_fetch(),
            arg("url"),
            Style::default().fg(colors.disabled),
        ),
        "web_search" => action("?", t.agent_tool_web_search(), arg("query")),
        "recall" => {
            // A reference to open, or the first query and how many more.
            let subject = match call.arguments["open"].as_str() {
                Some(reference) if !reference.trim().is_empty() => reference.trim().to_string(),
                _ => {
                    let queries = call.arguments["queries"].as_array();
                    let first = queries
                        .and_then(|list| list.first())
                        .and_then(|q| q.as_str())
                        .unwrap_or("")
                        .replace('\n', " ");
                    let more = queries.map_or(0, |list| list.len().saturating_sub(1));
                    if more > 0 {
                        format!("{} (+{more})", first.trim())
                    } else {
                        first.trim().to_string()
                    }
                }
            };
            action("↺", t.agent_tool_recall(), subject)
        }
        "skill" => action(
            "/",
            t.agent_tool_skill(),
            with_args(arg("name"), arg("args").trim()),
        ),
        // A fresh session: whom the work goes to and its first line; a fork
        // (and `fork` in logs written before `start_session` took its place):
        // the first line of the part of the work it takes over. `task` is
        // how such logs name a fresh one.
        "start_session" | "task" | "fork" => {
            let prompt = arg("prompt");
            let first = prompt.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            let forked = call.name == "fork" || arg("context") == "fork";
            if forked {
                action(
                    "&",
                    t.agent_tool_start_session_fork(),
                    first.trim().to_string(),
                )
            } else {
                action(
                    "&",
                    t.agent_tool_start_session(),
                    // A middle dot, not a colon: `default:` alone on a row read
                    // as a cut-off phrase.
                    format!("{} · {}", arg("agent"), first.trim()),
                )
            }
        }
        "question" => {
            // The first question, and how many more follow it.
            let questions = call.arguments["questions"].as_array();
            let first = questions
                .and_then(|list| list.first())
                .and_then(|q| q["question"].as_str())
                .unwrap_or("")
                .replace('\n', " ");
            let more = questions.map_or(0, |list| list.len().saturating_sub(1));
            let subject = if more > 0 {
                format!("{} (+{more})", first.trim())
            } else {
                first.trim().to_string()
            };
            action("¿", t.agent_tool_question(), subject)
        }
        // A goal or a loop offered on a card, under the glyph its row in the
        // state strip has once started.
        "suggest_goal" => action(
            crate::render::GOAL_GLYPH,
            t.agent_tool_suggest_goal(),
            crate::single_line(&arg("goal")),
        ),
        "suggest_loop" => {
            let prompt = crate::single_line(&arg("prompt"));
            let subject = match arg("interval").trim() {
                "" => prompt,
                every => format!("{every} · {prompt}"),
            };
            action(
                crate::render::LOOP_GLYPH,
                t.agent_tool_suggest_loop(),
                subject,
            )
        }
        // Every exchange with another agent opens with `&`, as a task does;
        // the verb tells which way it goes. A message to a session, by its
        // id: what it is says the verb, then its first line.
        "send_message" => {
            let text = arg("text");
            let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            let to = call.arguments["to"]
                .as_u64()
                .map(|n| n.to_string())
                .unwrap_or_else(|| arg("to"));
            let verb = match arg("kind").as_str() {
                "question" => t.agent_tool_send_question(),
                "reply" => t.agent_tool_send_reply(),
                "info" => t.agent_tool_send_info(),
                _ => t.agent_tool_send_message(),
            };
            action("&", verb, format!("{to} · {}", first.trim()))
        }
        // `agents` in logs written before the tool was renamed.
        "sessions" | "agents" => action("&", t.agent_tool_sessions(), String::new()),
        // The checklist written: how far it stands and the step at hand, as
        // its rule in the state strip counts; cleared, nothing.
        "checklist" => {
            fn status(item: &serde_json::Value) -> &str {
                item["status"].as_str().unwrap_or("")
            }
            let items = call.arguments["items"].as_array();
            let total = items.map_or(0, Vec::len);
            let done = items.map_or(0, |list| {
                list.iter()
                    .filter(|i| matches!(status(i), "done" | "completed"))
                    .count()
            });
            let current = items
                .and_then(|list| list.iter().find(|i| status(i) == "in_progress"))
                .and_then(|i| i["text"].as_str())
                .map(crate::single_line);
            let subject = match (total, current) {
                (0, _) => String::new(),
                (_, Some(step)) => format!("{done}/{total} · {}", step.trim()),
                (_, None) => format!("{done}/{total}"),
            };
            action("✓", t.agent_tool_checklist(), subject)
        }
        // What the agent set going: listed, or one of it stopped by its id.
        "jobs" => match arg("stop").trim() {
            "" => action("&", t.agent_tool_jobs(), String::new()),
            id => action("&", t.agent_tool_jobs_stop(), id.to_string()),
        },
        // The session's terminals, by their name; what was typed into one is
        // its first line, as a shell command shows its first.
        "terminals" => {
            let name = arg("session");
            match arg("action").as_str() {
                "read" => action("$", t.agent_tool_terminals_read(), name),
                "screen" => action("$", t.agent_tool_terminals_screen(), name),
                "interrupt" => action("$", t.agent_tool_terminals_interrupt(), name),
                "close" => action("$", t.agent_tool_terminals_close(), name),
                "send" => {
                    let typed: String = arg("input").chars().take(60).collect();
                    let keys = match &call.arguments["keys"] {
                        Value::Array(keys) => keys
                            .iter()
                            .filter_map(|key| key.as_str())
                            .collect::<Vec<_>>()
                            .join("+"),
                        // The tool takes one key name as a plain string too.
                        Value::String(key) => key.clone(),
                        _ => String::new(),
                    };
                    let subject = match (typed.trim(), keys.as_str()) {
                        ("", "") => name,
                        ("", keys) => format!("{name} · {keys}"),
                        (typed, "") => format!("{name} · {typed}"),
                        (typed, keys) => format!("{name} · {typed} · {keys}"),
                    };
                    action("$", t.agent_tool_terminals_send(), subject)
                }
                // `list`, and an action the tool names differently: listed.
                _ => action("$", t.agent_tool_terminals(), String::new()),
            }
        }
        // The debugger, in the editor gutter's marks: `●` for a breakpoint,
        // `→` for whatever moves the program or reads where it is.
        "debug" => {
            let breakpoint = || match call.arguments["line"].as_u64() {
                Some(line) => format!("{}:{line}", arg("file")),
                None => arg("file"),
            };
            match arg("action").as_str() {
                "start" => {
                    let target = match arg("command") {
                        command if command.is_empty() => arg("file"),
                        command => command,
                    };
                    action("→", t.agent_tool_debug_start(), target)
                }
                "breakpoint" if call.arguments["set"] == false => {
                    action("●", t.agent_tool_debug_clear_breakpoint(), breakpoint())
                }
                "breakpoint" => action("●", t.agent_tool_debug_set_breakpoint(), breakpoint()),
                "continue" => action("→", t.agent_tool_debug_continue(), String::new()),
                "step_over" => action("→", t.agent_tool_debug_step_over(), String::new()),
                "step_in" => action("→", t.agent_tool_debug_step_in(), String::new()),
                "step_out" => action("→", t.agent_tool_debug_step_out(), String::new()),
                "pause" => action("→", t.agent_tool_debug_pause(), String::new()),
                "stop" => action("→", t.agent_tool_debug_stop(), String::new()),
                "evaluate" => action(
                    "→",
                    t.agent_tool_debug_evaluate(),
                    arg("expression").replace('\n', " ").trim().to_string(),
                ),
                "frame" => action(
                    "→",
                    t.agent_tool_debug_frame(),
                    call.arguments["frame"]
                        .as_u64()
                        .map(|n| n.to_string())
                        .unwrap_or_default(),
                ),
                "state" => action("→", t.agent_tool_debug_state(), String::new()),
                // An action the tool will refuse, named as it was asked under
                // the tool's own name, as an unknown tool is: no verb of an
                // action that did not happen.
                other => action("→", &call.name, other.to_string()),
            }
        }
        // Another agent's message to this one: from whom, what it is, and
        // its first line; the rest folds under it.
        PEER_MESSAGE_TOOL if is_peer_message(call) => {
            let verb = match arg("kind").as_str() {
                "task" => t.agent_peer_task(),
                "fork" => t.agent_peer_fork(),
                "question" => t.agent_peer_question(),
                "info" => t.agent_peer_info(),
                _ => t.agent_peer_reply(),
            };
            let agent = arg("agent");
            let from = match call.arguments["panel"].as_u64() {
                Some(panel) => t.agent_peer_from_panel_fmt(&agent, &panel.to_string()),
                None => agent,
            };
            action("&", verb, format!("{from} · {}", arg("subject")))
        }
        name if mcp_parts(name).is_some() => {
            let (server, tool) = mcp_parts(name).unwrap_or_default();
            action(
                "*",
                t.agent_tool_mcp(),
                with_args(format!("{server}: {tool}"), &inline_args(&call.arguments)),
            )
        }
        _ => {
            let mut spans = vec![
                Span::styled(
                    call.name.clone(),
                    Style::default().fg(state).add_modifier(Modifier::BOLD),
                ),
                Span::raw(" "),
            ];
            spans.extend(marker.clone());
            spans.push(Span::styled(
                summarize_call(call, width.saturating_sub(4) as usize),
                fg,
            ));
            spans
        }
    }
}

/// The server and tool of an MCP call: `<server>__<tool>`, as `agent-mcp`
/// names the tools it brings in, or `mcp__<server>__<tool>`, as an external
/// agent reports one. No built-in tool has `__` in its name; a server whose
/// own name does is split at its first `__`.
pub(super) fn mcp_parts(name: &str) -> Option<(&str, &str)> {
    let name = name.strip_prefix("mcp__").unwrap_or(name);
    let (server, tool) = name.split_once("__")?;
    (!server.is_empty() && !tool.is_empty()).then_some((server, tool))
}

/// A call's arguments as `key=value` pairs on one line, a string bare and
/// anything else as JSON, so a headline reads as a command rather than an
/// object.
pub(super) fn inline_args(arguments: &Value) -> String {
    let Value::Object(map) = arguments else {
        return String::new();
    };
    map.iter()
        .map(|(key, value)| match value {
            Value::String(text) => format!("{key}={}", text.replace('\n', " ")),
            other => format!("{key}={other}"),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The lines of `item` at `width`, folded as `view` says when the item folds,
/// and whether it does. A block whose unfolded form is a single row has
/// nothing to fold, so it shows that row with no fold marker.
/// `stream_head` keeps the finished part of a streaming answer rendered
/// from one delta to the next (see [`render_streamed`]).
pub(super) fn render_item(
    item: &Item,
    view: ItemView,
    width: u16,
    colors: &ThemeColors,
    is_light: bool,
    stream_head: &mut Option<StreamedHead>,
) -> Cached {
    let mut foldable = is_foldable(item, view.fold);
    // Only reasoning can be foldable yet fit one row unfolded: a foldable tool
    // call has output or a second command line below its headline.
    if foldable && matches!(item, Item::Thinking { .. }) {
        foldable = render_body(
            item,
            false,
            false,
            width,
            colors,
            is_light,
            &mut Marks::default(),
        )
        .len()
            > 1;
    }
    // An answer folds only when a fence in it does draw a diagram.
    if let (true, Item::Assistant { text, .. }) = (foldable, item) {
        foldable = render_markdown_with(
            text.trim(),
            width.saturating_sub(2),
            colors,
            is_light,
            fold_diagrams(0),
            false,
        )
        .diagrams
            > 0;
    }
    // An answer's fold is its diagrams'.
    let collapsed = if matches!(item, Item::Assistant { .. }) {
        view.artifacts_folded
    } else {
        view.collapsed
    };
    // Folded, an answer shows every diagram as a card; unfolded, one too
    // tall for the panel — until the answer is unfolded by hand.
    let diagrams = if !matches!(item, Item::Assistant { .. }) {
        None
    } else if collapsed && foldable {
        fold_diagrams(0)
    } else if view.pinned || !foldable {
        None
    } else {
        view.artifact_rows
            .and_then(|rows| fold_diagrams(usize::from(rows)))
    };
    let mut marks = Marks {
        diagrams,
        whole: view.whole,
        stream_head: stream_head.take(),
        ..Marks::default()
    };
    let mut lines = render_body(
        item,
        collapsed && foldable,
        foldable,
        width,
        colors,
        is_light,
        &mut marks,
    );
    *stream_head = marks.stream_head.take();
    let capped = foldable && !collapsed && marks.folded_diagrams > 0;
    let Marks {
        mut links,
        copy: copy_marks,
        mut wide_diagrams,
        ..
    } = marks;
    let mut copy = vec![RowCopy::default(); lines.len()];
    for (line, row) in copy_marks {
        if let Some(slot) = copy.get_mut(line) {
            *slot = row;
        }
    }
    // The answer draws no dividing rule; a blank line above sets it apart
    // from the steps before it. Reasoning and tool calls stack with no gap.
    if matches!(item, Item::Assistant { .. }) && !lines.is_empty() {
        lines.insert(0, Line::default());
        copy.insert(0, RowCopy::default());
        for link in &mut links {
            link.line += 1;
        }
        for spot in &mut wide_diagrams {
            spot.line += 1;
        }
    }
    // Under the block's text, inside the gap a message of yours ends with.
    let mut rows = Vec::new();
    let mut pictures = picture_rows(item, view, width, colors, &mut rows);
    let at = if matches!(item, Item::User { .. }) {
        lines.len().saturating_sub(1)
    } else {
        lines.len()
    };
    for spot in &mut pictures {
        spot.line += at;
    }
    for link in &mut links {
        if link.line >= at {
            link.line += rows.len();
        }
    }
    for spot in &mut wide_diagrams {
        if spot.line >= at {
            spot.line += rows.len();
        }
    }
    copy.splice(at..at, std::iter::repeat_n(RowCopy::default(), rows.len()));
    lines.splice(at..at, rows);
    Cached {
        width,
        foldable,
        capped,
        lines,
        links,
        copy,
        pictures,
        wide_diagrams,
    }
}

/// Put `item`'s pictures under its `lines`: rows held for each picture
/// shown, a one-row card for each folded one — or each one at all when
/// there are no graphics to draw it with. Returns where the pictures go.
pub(super) fn picture_rows(
    item: &Item,
    view: ItemView,
    width: u16,
    colors: &ThemeColors,
    lines: &mut Vec<Line<'static>>,
) -> Vec<PictureSpot> {
    let dim = Style::default().fg(colors.disabled);
    let indent = " ".repeat(PICTURE_INDENT as usize);
    let mut spots = Vec::new();
    for (ordinal, (media_type, data)) in item_pictures(item).into_iter().enumerate() {
        let size = picture_size(data);
        let label = picture_label(media_type, size);
        match (view.pictures, size) {
            (Some(layout), Some(px)) if !view.artifacts_folded => {
                // The scrollbar gutter stays free.
                let max_cols = width.saturating_sub(PICTURE_INDENT + 1).max(1);
                let (cols, rows) = fit_cells(px, layout.cell_px, (max_cols, layout.max_rows));
                // Centred across the block, the gutter left out.
                let col = PICTURE_INDENT + (max_cols - cols) / 2;
                spots.push(PictureSpot {
                    line: lines.len(),
                    col,
                    cols,
                    rows,
                    key: picture_key(data),
                    item: 0,
                    ordinal,
                });
                // Seen only while the picture is not drawn over it.
                let pad = " ".repeat(usize::from(col));
                lines.push(Line::styled(format!("{pad}{label}"), dim));
                lines.extend((1..rows).map(|_| Line::default()));
            }
            (Some(_), Some(_)) => lines.push(Line::styled(format!("{indent}▸ {label}"), dim)),
            _ => lines.push(Line::styled(format!("{indent}{label}"), dim)),
        }
    }
    spots
}

/// What [`render_body`] marks on the lines it returns: the links, and how
/// rows read when copied (a row not listed is a line of its own).
#[derive(Default)]
pub(super) struct Marks {
    links: Vec<RowLink>,
    copy: Vec<(usize, RowCopy)>,
    /// Which diagrams of an answer fold to a card; set by the caller.
    diagrams: Option<DiagramFold>,
    /// All of a call's output, however long; set by the caller.
    whole: bool,
    /// How many diagrams did.
    folded_diagrams: usize,
    /// The diagrams too wide for the block, kept whole to be panned.
    wide_diagrams: Vec<DiagramSpot>,
    /// The rendered finished part of a streaming answer; set by the caller.
    stream_head: Option<StreamedHead>,
}

impl Marks {
    /// Row `line` carries on the row above it, behind `indent` columns.
    fn carry_on(&mut self, line: usize, indent: usize, join: Join) {
        let lead = indent as u16;
        self.copy.push((line, RowCopy { lead, join }));
    }
}

/// How a block is laid out: its fold and the room and colors it has.
#[derive(Clone, Copy)]
struct Look<'a> {
    collapsed: bool,
    foldable: bool,
    width: u16,
    colors: &'a ThemeColors,
    is_light: bool,
}

/// The lines of `item` itself, without the gap [`render_item`] puts above it;
/// `foldable` decides whether it carries a fold marker. What it marks up goes
/// to `marks`.
pub(super) fn render_body(
    item: &Item,
    collapsed: bool,
    foldable: bool,
    width: u16,
    colors: &ThemeColors,
    is_light: bool,
    marks: &mut Marks,
) -> Vec<Line<'static>> {
    let look = Look {
        collapsed,
        foldable,
        width,
        colors,
        is_light,
    };
    let dim = Style::default().fg(colors.disabled);
    match item {
        Item::User { .. } => user_body(item, &look, marks),
        Item::System { .. } => system_body(item, &look, marks),
        Item::Thinking { .. } => thinking_body(item, &look, marks),
        Item::Assistant { .. } => assistant_body(item, &look, marks),
        Item::Tool { .. } => tool_body(item, &look, marks),
        Item::Notice { text, kind } => {
            let (glyph, glyph_color, text_color) = match kind {
                NoticeKind::Info => ("·", colors.info, colors.disabled),
                NoticeKind::Warn => ("!", colors.warning, colors.warning),
                NoticeKind::Error => ("✗", colors.error, colors.error),
            };
            // No rule: a notice marks a moment in the flow, as the steps
            // around it do, and its glyph sets it apart.
            annotation(
                Span::styled(
                    format!("{glyph} "),
                    Style::default()
                        .fg(glyph_color)
                        .add_modifier(Modifier::BOLD),
                ),
                text.trim(),
                Style::default().fg(text_color),
                None,
                width,
                colors,
                is_light,
            )
        }
        Item::RunEnd {
            elapsed_ms,
            at,
            ok,
            paused,
            live,
            cut,
        } => {
            // The live run clock, frozen where it stood: right-aligned under
            // the last block, with no rule, and the time the run ended. A pause
            // shows as `‖` in place of the resting `✻` and needs no status.
            // Only a pause still on stands out; a resting glyph is dimmed, so
            // it reads apart from the animated one.
            let glyph = if *paused { PAUSED_GLYPH } else { RUN_GLYPH };
            let glyph_style = if *live {
                Style::default()
                    .fg(colors.warning)
                    .add_modifier(Modifier::BOLD)
            } else {
                dim
            };
            let mut text = run_end_text(*elapsed_ms, at);
            if *cut {
                text.push_str(" · ");
                text.push_str(termide_i18n::t().agent_run_cut_off());
            }
            let mut spans = vec![
                Span::styled(format!("{glyph} "), glyph_style),
                Span::styled(text, dim),
            ];
            if !*paused || !*ok {
                spans.push(Span::raw(" "));
                spans.push(status_span(*ok, colors));
            }
            vec![right_meta(width, spans)]
        }
    }
}

/// The user's message, on its plate.
fn user_body(item: &Item, look: &Look, marks: &mut Marks) -> Vec<Line<'static>> {
    let Item::User {
        text, at, command, ..
    } = item
    else {
        return Vec::new();
    };
    let Look {
        collapsed,
        width,
        colors,
        is_light,
        ..
    } = *look;
    let t = termide_i18n::t();
    let trimmed = text.trim();
    let all: Vec<&str> = trimmed.lines().collect();
    let mark = Style::default()
        .fg(colors.info)
        .add_modifier(Modifier::BOLD);
    let bold = Style::default().add_modifier(Modifier::BOLD);
    // The plate is a blank line, the text, the time, and a blank line —
    // all on the faint background, with an even margin around them.
    let mut plate = vec![Line::default()];
    if let Some(command) = command {
        // Headed by the command as typed; what it expanded to — what
        // the model got — folds to a line count under it.
        let mut head = Builder::new(width, colors, is_light);
        head.styled("› ", mark);
        head.push_style(bold);
        head.text(command.trim());
        head.pop_style();
        head.end_paragraph();
        plate.extend(head.finish().lines);
        if collapsed {
            plate.push(Line::styled(
                format!("  {}", t.agent_more_lines(all.len())),
                Style::default().fg(colors.fg),
            ));
        } else {
            // Indented under the command, keeping the text's own lines.
            let (body, copy) = wrap_plain(
                trimmed,
                width.saturating_sub(2),
                Style::default().fg(colors.fg),
                colors,
                is_light,
            );
            mark_wraps(marks, plate.len() + 1, 2, &copy);
            plate.extend(body.into_iter().map(|mut line| {
                line.spans.insert(0, Span::raw("  "));
                line
            }));
        }
    } else if collapsed && all.len() > USER_PREVIEW_LINES {
        // A long paste folds to its first line, a "… N more lines"
        // marker, then the last few — the ellipsis between first and
        // last, like every other block. The model still gets the whole
        // message; this is only the transcript.
        let (hidden, tail_start) = fold_split(all.len());
        let (rows, copy) = prompt_rows(
            &all[..FOLD_HEAD_LINES].join("\n"),
            Span::styled("› ", mark),
            width,
            bold,
            colors,
            is_light,
        );
        mark_wraps(marks, plate.len() + 1, 2, &copy);
        plate.extend(rows);
        plate.push(Line::styled(
            format!("  {}", t.agent_more_lines(hidden)),
            Style::default().fg(colors.fg),
        ));
        let (rows, copy) = prompt_rows(
            &all[tail_start..].join("\n"),
            Span::raw("  "),
            width,
            bold,
            colors,
            is_light,
        );
        mark_wraps(marks, plate.len() + 1, 2, &copy);
        plate.extend(rows);
    } else {
        let (rows, copy) = prompt_rows(
            trimmed,
            Span::styled("› ", mark),
            width,
            bold,
            colors,
            is_light,
        );
        // The plate is drawn a row down, under the gap above it.
        mark_wraps(marks, plate.len() + 1, 2, &copy);
        plate.extend(rows);
    }
    if !at.is_empty() {
        push_time_meta(&mut plate, width, at, true, colors.fg, colors);
    }
    plate.push(Line::default());
    fill_bg(&mut plate, width, colors.disabled);
    // A plain gap above the plate keeps it off the block before it (the
    // last answer's time), since the user block has no leading rule.
    // A plain gap below it sets the steps that follow apart too.
    let mut content = vec![Line::default()];
    content.append(&mut plate);
    content.push(Line::default());
    content
}
/// The system prompt, folding like a tool.
fn system_body(item: &Item, look: &Look, marks: &mut Marks) -> Vec<Line<'static>> {
    let Item::System { text } = item else {
        return Vec::new();
    };
    let Look {
        collapsed,
        foldable,
        width,
        colors,
        is_light,
    } = *look;
    let t = termide_i18n::t();
    let dim = Style::default().fg(colors.disabled);
    let prompt = text.trim();
    let all: Vec<&str> = prompt.lines().collect();
    // The first line carries the `#` and the fold marker (when foldable);
    // continuation lines indent to match.
    let head = |first: bool| -> Vec<Span<'static>> {
        if !first {
            return vec![Span::raw("  ")];
        }
        let mut spans = vec![Span::styled("# ", dim)];
        if foldable {
            spans.push(Span::styled(if collapsed { "▸ " } else { "▾ " }, dim));
        }
        spans
    };
    let mut lines: Vec<Line<'static>> = Vec::new();
    if foldable && collapsed {
        let (hidden, tail_start) = fold_split(all.len());
        for (i, line) in all[..FOLD_HEAD_LINES].iter().enumerate() {
            let mut spans = head(i == 0);
            spans.push(Span::styled((*line).to_string(), dim));
            lines.push(Line::from(spans));
        }
        lines.push(Line::styled(
            format!("  {}", t.agent_more_lines(hidden)),
            dim,
        ));
        for line in &all[tail_start..] {
            let mut spans = head(false);
            spans.push(Span::styled((*line).to_string(), dim));
            lines.push(Line::from(spans));
        }
    } else {
        let (mut body, copy) = wrap_plain(prompt, width.saturating_sub(2), dim, colors, is_light);
        // Under the rule above the block.
        let indent = head(false).iter().map(|s| width_of(&s.content)).sum();
        mark_wraps(marks, 1, indent, &copy);
        for (i, line) in body.iter_mut().enumerate() {
            for span in head(i == 0).into_iter().rev() {
                line.spans.insert(0, span);
            }
        }
        lines.append(&mut body);
    }
    let mut framed = vec![separator(width, colors)];
    framed.append(&mut lines);
    framed
}
/// A reasoning block.
fn thinking_body(item: &Item, look: &Look, marks: &mut Marks) -> Vec<Line<'static>> {
    let Item::Thinking {
        text,
        cost,
        streaming,
        ..
    } = item
    else {
        return Vec::new();
    };
    let Look {
        collapsed,
        foldable,
        width,
        colors,
        is_light,
    } = *look;
    let t = termide_i18n::t();
    let dim = Style::default().fg(colors.disabled);
    let accent = Style::default().fg(if *streaming {
        colors.info
    } else {
        colors.disabled
    });
    let reasoning = without_heading_marks(text.trim());
    let reasoning = reasoning.as_ref();
    if reasoning.is_empty() {
        return Vec::new();
    }
    // The `@` glyph and the block's localized action, like a tool's.
    let mut head = vec![
        Span::styled("@ ", accent),
        Span::styled(format!("{} ", t.agent_thinking()), accent),
    ];
    if foldable {
        head.push(Span::styled(if collapsed { "▸ " } else { "▾ " }, dim));
    }
    if collapsed {
        // Still streaming, the headline follows the reasoning: its
        // latest line, not the first.
        let line = if *streaming {
            reasoning.lines().rev().find(|l| !l.trim().is_empty())
        } else {
            reasoning.lines().next()
        };
        head.push(Span::styled(line.unwrap_or("").to_string(), dim));
        // Folded, the headline stands alone: the prefill and generation
        // lines are one unfold away.
        return row_with_meta(head, Vec::new(), true, width);
    }
    let indent: usize = head.iter().map(|s| width_of(&s.content)).sum();
    let (mut lines, copy) = wrap_plain(
        reasoning,
        width.saturating_sub(indent as u16),
        dim,
        colors,
        is_light,
    );
    mark_wraps(marks, 0, indent, &copy);
    let mut head = Some(head);
    for line in &mut lines {
        let prefix = head
            .take()
            .unwrap_or_else(|| vec![Span::raw(" ".repeat(indent))]);
        for span in prefix.into_iter().rev() {
            line.spans.insert(0, span);
        }
    }
    // The reasoning block shows only the prefill/generation indicators
    // (no wall-clock time — that belongs to the answer).
    if let Some(cost) = cost {
        lines.extend(cost_lines(width, cost, colors));
    }
    lines
}
/// The answer, with its error, time and the run's total.
fn assistant_body(item: &Item, look: &Look, marks: &mut Marks) -> Vec<Line<'static>> {
    let Item::Assistant {
        text,
        streaming,
        error,
        at,
        cost,
        run_ms,
    } = item
    else {
        return Vec::new();
    };
    let Look {
        width,
        colors,
        is_light,
        ..
    } = *look;
    let dim = Style::default().fg(colors.disabled);
    let mark = Style::default()
        .fg(colors.info)
        .add_modifier(Modifier::BOLD);
    let mut lines: Vec<Line<'static>> = Vec::new();
    let answer = text.trim();
    if !answer.is_empty() {
        // Reserve the marker's width and indent wrapped lines under it,
        // so the accent `›` never pushes the first line over the edge.
        // A diagram `marks` says folds is a one-line card. A streaming
        // answer folds none, and lays out only what came since its
        // last finished block.
        let body = if *streaming && marks.diagrams.is_none() {
            render_streamed(
                &mut marks.stream_head,
                answer,
                width.saturating_sub(2),
                colors,
                is_light,
                true,
            )
        } else {
            render_markdown_with(
                answer,
                width.saturating_sub(2),
                colors,
                is_light,
                marks.diagrams,
                true,
            )
        };
        marks.folded_diagrams = body.folded_diagrams;
        // Past the `› ` mark, a wide diagram's content starts four
        // columns in and has the rest of the width.
        marks
            .wide_diagrams
            .extend(body.wide_diagrams.iter().map(|wide| {
                let col = wide.lead + 2;
                DiagramSpot {
                    line: lines.len() + wide.line,
                    rows: wide.rows,
                    col,
                    cols: wide.cols,
                    view: width.saturating_sub(col),
                    item: 0,
                    index: wide.index,
                }
            }));
        // Past the `› ` mark the answer's links sit two columns in.
        // Copied, the mark and the indent under it are decoration.
        marks
            .copy
            .extend(body.copy.iter().enumerate().map(|(i, row)| {
                (
                    lines.len() + i,
                    RowCopy {
                        lead: row.lead + 2,
                        ..*row
                    },
                )
            }));
        marks
            .links
            .extend(body.links.into_iter().map(|link| RowLink {
                line: lines.len() + link.line,
                start: link.start as usize + 2,
                end: link.end as usize + 2,
                href: link.url,
                id: link.id,
            }));
        for (i, mut line) in body.lines.into_iter().enumerate() {
            line.spans.insert(
                0,
                if i == 0 {
                    Span::styled("› ", mark)
                } else {
                    Span::raw("  ")
                },
            );
            lines.push(line);
        }
    }
    if let Some(error) = error {
        // Wrap the error under a `✗` marker, indenting continuation
        // lines, so a long message reflows instead of being clipped.
        let style = Style::default().fg(colors.error);
        let (mut body, copy) = wrap_plain(error, width.saturating_sub(2), style, colors, is_light);
        mark_wraps(marks, lines.len(), 2, &copy);
        for (i, line) in body.iter_mut().enumerate() {
            line.spans.insert(
                0,
                if i == 0 {
                    Span::styled("✗ ", style)
                } else {
                    Span::raw("  ")
                },
            );
        }
        lines.append(&mut body);
    }
    // An empty answer draws nothing at all — a bare turn (reasoning or
    // tools only) has no final message, and while streaming the live
    // spinner stands in for it.
    if lines.is_empty() {
        return lines;
    }
    // The answer carries the wall-clock time and status, like the user's
    // message; the prefill/generation indicators appear here only when a
    // turn does not reason (otherwise the reasoning block holds them).
    if !at.is_empty() {
        push_time_meta(
            &mut lines,
            width,
            at,
            error.is_none(),
            colors.disabled,
            colors,
        );
        if let Some(cost) = cost {
            lines.extend(cost_lines(width, cost, colors));
        }
    }
    // The run's total from the request, marked `✻` so it does not read
    // as one more block's own `🕒`.
    if let Some(ms) = run_ms {
        lines.push(right_meta(
            width,
            // The clock at rest, dimmed apart from the animated one.
            vec![Span::styled(format!("{RUN_GLYPH} {}", fmt_dur(*ms)), dim)],
        ));
    }
    lines
}
/// A tool call: its headline, output and timing.
fn tool_body(item: &Item, look: &Look, marks: &mut Marks) -> Vec<Line<'static>> {
    let Item::Tool {
        call,
        result,
        live,
        at,
        duration_ms,
        waited_ms,
        waiting,
    } = item
    else {
        return Vec::new();
    };
    let Look {
        collapsed,
        foldable,
        width,
        colors,
        ..
    } = *look;
    let t = termide_i18n::t();
    let dim = Style::default().fg(colors.disabled);
    let running = is_live(item);
    let edit = result
        .as_ref()
        .filter(|_| call.name == "edit")
        .and_then(edit_view);
    let body = match (&edit, result, live) {
        (Some(edit), _, _) => edit.hunks.clone(),
        (None, Some(result), _) => result.plain_text(),
        (None, None, Some(live)) => live.clone(),
        (None, None, None) => String::new(),
    };
    // Trim the stray blank lines around the output, so the padding stays
    // even; the first line keeps its indent, which a file's numbers line up by.
    let all: Vec<&str> = body
        .trim_end()
        .lines()
        .skip_while(|line| line.trim().is_empty())
        .collect();
    // An edit's line counts stand at its headline's end, kept when a
    // long path is clipped.
    let stats = edit
        .as_ref()
        .map_or_else(Vec::new, |edit| edit_stats(edit, colors));
    let marker = foldable.then(|| Span::styled(if collapsed { "▸ " } else { "▾ " }, dim));
    // The meta of a finished call is how long it took (`🕒`, when
    // known), never a wall-clock time. A single-row block carries the
    // `🕒` alone, its prefix's color telling how it ended; a taller one
    // ends with a meta row that adds the status glyph.
    let finished = !at.is_empty();
    let ok = result.as_ref().is_none_or(|r| !r.is_error);
    let state = tool_state_color(running, ok, colors);
    let clock = tool_clock(*waited_ms, *waiting, result.as_ref(), *duration_ms, colors);
    let one_row =
        |head: Vec<Span<'static>>, clip: bool| row_with_meta(head, clock.clone(), clip, width);
    if collapsed {
        // Folded, a finished call is its headline alone — a shell
        // call's first command line — and its timing is one unfold
        // away; a live one keeps the meta, where a wait on a
        // permission answer ticks.
        // A shell call's command clips to its first line; any other
        // call's subject wraps, read in full without unfolding.
        let meta = if finished { stats } else { clock };
        // Where the headline's subject starts, for the artifact card.
        let mut subject_at = 2;
        let mut lines = match shell_command(call) {
            Some(command) => {
                let mut head = shell_prefix(call, state);
                head.extend(marker);
                let first = command.lines().next().unwrap_or("").to_string();
                head.push(Span::styled(first, dim));
                row_with_meta(head, meta, true, width)
            }
            None => {
                let mut rows = Vec::new();
                let lines = wrapped_row_with_meta(
                    tool_headline(call, marker, width, state, colors),
                    meta,
                    width,
                    &mut rows,
                    marks,
                );
                subject_at = rows.first().map_or(2, |&(_, start, _)| start);
                marks.links.extend(headline_links(call, rows));
                lines
            }
        };
        push_artifact_card(
            call,
            result.as_ref(),
            subject_at,
            width,
            colors,
            &mut lines,
            marks,
        );
        return lines;
    }
    let mut subject_at = 2;
    let mut lines = match shell_command(call) {
        Some(command) => command_lines(call, &command, marker, width, state, colors, marks),
        None => {
            let mut rows = Vec::new();
            let lines = wrapped_row_with_meta(
                tool_headline(call, marker, width, state, colors),
                stats,
                width,
                &mut rows,
                marks,
            );
            subject_at = rows.first().map_or(2, |&(_, start, _)| start);
            marks.links.extend(headline_links(call, rows));
            lines
        }
    };
    push_artifact_card(
        call,
        result.as_ref(),
        subject_at,
        width,
        colors,
        &mut lines,
        marks,
    );
    // An edit's result is a unified diff, painted like the git diff
    // panel paints one.
    let kinds = (call.name == "edit").then(|| diff_kinds(&all));
    let kind = |i: usize| kinds.as_ref().map(|k| k[i]);
    // A running call shows the newest output, where progress is; a
    // finished one shows its output from the top.
    // Another agent's message is read whole, as the user's own is.
    let peer = is_peer_message(call);
    let (start, end) = if peer || marks.whole {
        (0, all.len())
    } else if running {
        (all.len().saturating_sub(EXPANDED_OUTPUT_LINES), all.len())
    } else {
        (0, all.len().min(EXPANDED_OUTPUT_LINES))
    };
    if start > 0 {
        lines.push(Line::styled(
            format!("  {}", t.agent_more_lines_above(start)),
            dim,
        ));
    }
    for (i, line) in all.iter().enumerate().take(end).skip(start) {
        // A tab is dropped when drawn, gluing a file's line to its number.
        let line = &*termide_ui::grapheme_utils::expand_tabs(line, OUTPUT_TAB);
        if peer || call.name == "question" || kind(i) == Some(DiffKind::Summary) {
            // The answers, a message, and an edit's text outside a
            // diff (an error), are prose: a list item hangs under
            // its text. Any other output wraps under its indent.
            prose_output_lines(line, width, colors, &mut lines, marks);
        } else {
            output_lines(line, kind(i), width, colors, &mut lines, marks);
        }
    }
    if end < all.len() {
        lines.push(Line::styled(
            format!("  {}", t.agent_more_lines(all.len() - end)),
            dim,
        ));
    }
    if edit.as_ref().is_some_and(|edit| edit.loose) {
        let note = t.agent_edit_loose_match();
        prose_output_lines(note, width, colors, &mut lines, marks);
    }
    // Who let the call run or refused it, unless the rules simply did;
    // a command the user ran says so, the one thing that sets its
    // block apart from the agent's.
    let note = if is_user_command(call) {
        Some(format!("✓ {}", t.agent_perm_note_user_ran()))
    } else {
        result
            .as_ref()
            .and_then(|r| r.permission.as_deref())
            .and_then(permission_text)
    };
    if let Some(text) = note {
        prose_output_lines(&text, width, colors, &mut lines, marks);
    }
    if !finished && !clock.is_empty() {
        // Still running, the wait is all there is to show.
        if lines.len() == 1 {
            let row = lines.pop().unwrap_or_default();
            lines = row_with_meta(row.spans, clock.clone(), false, width);
        } else {
            lines.push(right_meta(width, clock.clone()));
        }
    }
    if finished {
        // A lone headline row takes the clock at its end, as when folded.
        if lines.len() == 1 {
            let row = lines.pop().unwrap_or_default();
            lines = one_row(row.spans, false);
        } else {
            let mut meta = clock.clone();
            if !meta.is_empty() {
                meta.push(Span::raw(" "));
            }
            meta.push(status_span(ok, colors));
            lines.push(right_meta(width, meta));
        }
    }
    lines
}

/// An edit's line counts, `+added −removed`, for its headline's end.
fn edit_stats(edit: &EditView, colors: &ThemeColors) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    if edit.added > 0 {
        spans.push(Span::styled(
            format!("+{}", edit.added),
            Style::default().fg(colors.success),
        ));
    }
    if edit.removed > 0 {
        if !spans.is_empty() {
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled(
            format!("−{}", edit.removed),
            Style::default().fg(colors.error),
        ));
    }
    spans
}

/// A call's timing: a wait on a permission answer first, as the pause it
/// was (`‖`, marked while the question is up), what a subagent's model
/// calls spent, then the call's own duration.
fn tool_clock(
    waited_ms: Option<u32>,
    waiting: bool,
    result: Option<&ToolResultMessage>,
    duration_ms: Option<u32>,
    colors: &ThemeColors,
) -> Vec<Span<'static>> {
    let dim = Style::default().fg(colors.disabled);
    let mut clock: Vec<Span<'static>> = Vec::new();
    if let Some(ms) = waited_ms {
        let style = if waiting {
            Style::default().fg(colors.warning)
        } else {
            dim
        };
        clock.push(Span::styled(
            format!("{PAUSED_GLYPH} {}", fmt_dur(ms)),
            style,
        ));
    }
    // What a subagent's model calls spent, as the session's totals
    // show tokens.
    if let Some(spent) = result.and_then(|r| r.spent()) {
        if !clock.is_empty() {
            clock.push(Span::raw(" "));
        }
        clock.push(Span::styled(spent_label(&spent), dim));
    }
    if let Some(ms) = duration_ms {
        if !clock.is_empty() {
            clock.push(Span::raw(" "));
        }
        clock.push(Span::styled(format!("🕒 {}", fmt_dur(ms)), dim));
    }
    clock
}

/// The lines of an annotation: `glyph` then `text` wrapped under it, with an
/// optional trailing status glyph after the last word.
pub(super) fn annotation(
    glyph: Span<'static>,
    text: &str,
    style: Style,
    status: Option<Span<'static>>,
    width: u16,
    colors: &ThemeColors,
    is_light: bool,
) -> Vec<Line<'static>> {
    let mut builder = Builder::new(width.saturating_sub(2), colors, is_light);
    builder.push_style(style);
    builder.text(text);
    builder.pop_style();
    if let Some(status) = status {
        builder.styled(status.content, status.style);
    }
    builder.end_paragraph();
    let mut lines = builder.finish().lines;
    for (i, line) in lines.iter_mut().enumerate() {
        let lead = if i == 0 {
            glyph.clone()
        } else {
            Span::raw("  ")
        };
        line.spans.insert(0, lead);
    }
    lines
}
