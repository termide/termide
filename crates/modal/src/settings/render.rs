//! Settings modal rendering: sidebar, content fields, LSP edit form,
//! keybindings list, and the action-button bar.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    widgets::{Block, Borders, Clear, Widget},
};
use termide_i18n as i18n;
use termide_theme::Theme;
use unicode_width::UnicodeWidthStr;

use crate::base::button_style;

use super::fields::{fields_for_tab, ContentRow, FieldDescriptor, FieldType};
use super::kb::{kb_binding_names, kb_keys_of};
use super::{
    button_spans, FocusArea, KbCapture, KbMode, KbRow, KbSlot, SettingsModal, SettingsTab,
    SidebarRow, BUTTON_RESET, ENUM_PICKER_MAX_VISIBLE,
};

/// Width reserved for field labels, and therefore where values line up.
///
/// Measured from the labels actually in use rather than fixed at 32 columns:
/// a translated label — "Всегда отсоединяемая сессия (Unix)" is 34 — would
/// otherwise be truncated or run under its own value. Capped at half the
/// content width so a long label cannot squeeze the values out.
fn label_column_width(tab: SettingsTab, area_width: u16) -> usize {
    const MIN: usize = 24;
    /// Blank columns between the longest label and the values, so that a label
    /// filling the column does not end up touching its own value.
    const GAP: usize = 2;

    let widest = fields_for_tab(tab)
        .iter()
        .map(|d| d.label.width())
        .max()
        .unwrap_or(MIN);

    // Capped by what the values need, not by an arbitrary half: with a hard
    // half-width cap the column landed exactly on the longest label at the
    // sizes this modal actually opens at, leaving no gap at all.
    const MIN_VALUE_WIDTH: usize = 12;
    let cap = (area_width as usize)
        .saturating_sub(MIN_VALUE_WIDTH)
        .max(MIN);
    (widest + GAP).clamp(MIN, cap)
}

/// `text` broken into lines of at most `width` columns, at spaces.
fn wrap_words(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let needed = if line.is_empty() {
            word.width()
        } else {
            line.width() + 1 + word.width()
        };
        if needed > width && !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// `value` cut to `max` display columns with a trailing `…` when it does not
/// fit. Widths, not bytes: a byte cut lands inside a multi-byte character
/// (a Cyrillic label, say) and panics.
fn fit_width(value: String, max: usize) -> String {
    if max > 2 {
        termide_ui::path_utils::truncate_right(&value, max)
    } else {
        value
    }
}

impl SettingsModal {
    // ---- Rendering helpers ----

    /// Render the left sidebar with section leaves and the expandable Keybindings group.
    pub(super) fn render_sidebar(&mut self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        if area.width < 3 || area.height < 1 {
            return;
        }
        let width = area.width as usize;
        let visible = area.height as usize;
        self.clamp_sidebar_scroll(visible);

        let rows = self.visible_sidebar_rows();
        let focused = self.focus == FocusArea::Sidebar;
        // Only show the cursor highlight when the sidebar actually has focus.
        // When the user moves focus to Content/Buttons, the section title is
        // already shown in the content area header, so keeping a highlighted
        // row here would only confuse where the real focus lives.
        let active_cursor = if focused {
            Some(self.sidebar_cursor)
        } else {
            None
        };

        let kb_label = Self::kb_group_label();

        for row_i in 0..visible {
            let idx = self.sidebar_scroll + row_i;
            if idx >= rows.len() {
                break;
            }
            let y = area.y + row_i as u16;
            let is_selected = active_cursor == Some(idx);

            if is_selected {
                for x in area.x..area.x + area.width {
                    buf[(x, y)]
                        .set_style(Style::default().bg(theme.selected_bg).fg(theme.selected_fg));
                }
            }

            let (prefix, label): (String, String) = match rows[idx] {
                SidebarRow::Leaf(tab) => (" ".to_string(), tab.label()),
                SidebarRow::KbGroupHeader => (
                    if self.keybindings_expanded {
                        "▼ "
                    } else {
                        "▶ "
                    }
                    .to_string(),
                    kb_label.clone(),
                ),
                SidebarRow::KbChild(i) => ("   ".to_string(), Self::kb_section_label(i)),
            };

            let style = if is_selected {
                Style::default()
                    .fg(theme.selected_fg)
                    .bg(theme.selected_bg)
                    .add_modifier(Modifier::BOLD)
            } else if matches!(rows[idx], SidebarRow::KbGroupHeader) {
                Style::default().fg(theme.fg).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.fg)
            };

            let full = format!("{}{}", prefix, label);
            let max_w = width.saturating_sub(1);
            // Columns, not characters: a CJK label is two a character.
            let display = if max_w > 1 {
                termide_ui::path_utils::truncate_right(&full, max_w)
            } else {
                full
            };
            buf.set_string(area.x + 1, y, &display, style);
        }

        self.last_sidebar_area = Some(area);
    }

    /// Render the bottom button bar using standard button style.
    pub(super) fn render_buttons(&mut self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        if area.width < 4 {
            return;
        }
        let y = area.y;

        // Separator line
        for x in area.x..area.x + area.width {
            buf[(x, y)]
                .set_char('─')
                .set_style(Style::default().fg(theme.disabled));
        }

        // A question waiting in the button row is written over the separator,
        // right above the answers.
        if let Some(prompt) = self.confirm_prompt() {
            let text = format!(" {prompt} ");
            let width = (text.width() as u16).min(area.width);
            let x = area.x + (area.width - width) / 2;
            buf.set_stringn(
                x,
                y,
                &text,
                width as usize,
                Style::default()
                    .fg(theme.accented_fg)
                    .add_modifier(Modifier::BOLD),
            );
        }

        // Buttons on the next row
        let by = y + 1;
        if by >= area.y + area.height {
            self.last_buttons_area = Some(area);
            return;
        }

        let labels = self.button_labels();
        let spans = button_spans(area.x, area.width, &labels);

        for (i, label) in labels.iter().enumerate() {
            let mut x = spans[i].0;
            let is_selected = self.focus == FocusArea::Buttons && self.selected_button == i;
            let inert = !self.confirming() && i == BUTTON_RESET && !self.reset_available;
            let style = if inert && !is_selected {
                Style::default().fg(theme.disabled)
            } else {
                button_style(is_selected, theme)
            };
            let btn = format!("[ {} ]", label);
            for ch in btn.chars() {
                if x < (area.x as usize) + area.width as usize {
                    buf[(x as u16, by)].set_char(ch).set_style(style);
                    x += 1;
                }
            }
        }

        self.last_buttons_area = Some(Rect::new(area.x, by, area.width, 1));
    }

    /// Render a section title at the top of `area`. Returns the remaining area
    /// below the title (title row + blank row consumed).
    fn render_section_title(area: Rect, buf: &mut Buffer, theme: &Theme, title: &str) -> Rect {
        if area.height < 3 {
            return area;
        }
        buf.set_string(
            area.x + 2,
            area.y,
            title,
            Style::default()
                .fg(theme.accented_fg)
                .add_modifier(Modifier::BOLD),
        );
        Rect::new(area.x, area.y + 2, area.width, area.height - 2)
    }

    /// Render content area with field rows.
    pub(super) fn render_content(&mut self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        // Keybindings tab — dedicated renderer (renders its own title).
        if self.active_tab == SettingsTab::Keybindings {
            let section_name = Self::kb_section_label(self.kb_section);
            let title = format!("{} › {}", Self::kb_group_label(), section_name);
            let inner = Self::render_section_title(area, buf, theme, &title);
            self.render_keybindings(inner, buf, theme);
            self.last_content_area = Some(inner);
            return;
        }

        // Regular tab: title + grouped fields. A connection's or a server's
        // page names what it has open.
        let open = match self.field_tab() {
            SettingsTab::Connection => self.open_connection_name(),
            SettingsTab::LspServer => self.open_lsp_server_name(),
            SettingsTab::DebuggerPage => self.open_debugger_name(),
            _ => None,
        };
        let title = match open {
            Some(name) => format!("{} › {name}", self.active_tab.label()),
            None => self.active_tab.label(),
        };
        let area = Self::render_section_title(area, buf, theme, &title);

        let rows = self.content_rows();
        if rows.is_empty() {
            self.last_content_area = Some(area);
            return;
        }

        let visible_rows = area.height as usize;
        self.content_visible = visible_rows;
        self.clamp_scroll(visible_rows);

        let fields = fields_for_tab(self.field_tab());
        let label_width = label_column_width(self.field_tab(), area.width);
        let value_x = area.x as usize + 2 + label_width;
        let max_value_width = (area.x as usize + area.width as usize).saturating_sub(value_x);

        for row_off in 0..visible_rows {
            let row_idx = self.content_scroll + row_off;
            if row_idx >= rows.len() {
                break;
            }
            let y = area.y + row_off as u16;
            let row = rows[row_idx];
            let is_focused = self.focus == FocusArea::Content
                && row_idx == self.field_cursor
                && row.is_selectable();

            if is_focused {
                for x in area.x..area.x + area.width {
                    buf[(x, y)]
                        .set_style(Style::default().bg(theme.selected_bg).fg(theme.selected_fg));
                }
            }

            match row {
                ContentRow::Header(label) => {
                    let text = format!("── {} ──", label);
                    buf.set_string(
                        area.x + 2,
                        y,
                        &text,
                        Style::default()
                            .fg(theme.disabled)
                            .add_modifier(Modifier::BOLD),
                    );
                }
                ContentRow::Spacer => {
                    // Intentionally blank row between groups.
                }
                ContentRow::Field(field_idx) => {
                    let Some(desc) = fields.get(field_idx) else {
                        continue;
                    };
                    let label_style = if is_focused {
                        Style::default()
                            .fg(theme.selected_fg)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(theme.fg)
                    };

                    // Leaves a column before the value: a wide (CJK) label
                    // cut to the full column would touch it.
                    let label_text =
                        fit_width(desc.label.to_string(), label_width.saturating_sub(1));
                    buf.set_string(area.x + 2, y, label_text, label_style);

                    // Being edited, the value is the shared input field, with
                    // its cursor and selection.
                    if self.editing && is_focused {
                        let width = max_value_width.saturating_sub(1) as u16;
                        let field = Rect::new(value_x as u16, y, width, 1);
                        let render = if self.is_api_key_field(field_idx) {
                            crate::base::render_masked_text_input
                        } else {
                            crate::base::render_text_input
                        };
                        render(buf, field, &mut self.edit_input, true, theme);
                        self.edit_area = Some(field);
                        continue;
                    }
                    let value = self.format_field_value(desc, field_idx);

                    let value_style = if is_focused {
                        Style::default().fg(theme.selected_fg)
                    } else {
                        match desc.field_type {
                            FieldType::Bool | FieldType::Enum => {
                                Style::default().fg(theme.accented_fg)
                            }
                            _ => Style::default().fg(theme.fg),
                        }
                    };

                    let display_value = fit_width(value, max_value_width);
                    buf.set_string(value_x as u16, y, &display_value, value_style);
                    // A refused value says why, after the value kept.
                    let refused = self
                        .page_error()
                        .filter(|(field, _)| *field == field_idx && !self.editing)
                        .map(|(_, error)| error.as_str())
                        .or_else(|| {
                            (self.field_tab() == SettingsTab::Connection)
                                .then(|| self.connection_warning(field_idx))
                                .flatten()
                        });
                    if let Some(error) = refused {
                        let x = value_x + display_value.width() + 2;
                        let room = (area.x as usize + area.width as usize).saturating_sub(x);
                        buf.set_string(
                            x as u16,
                            y,
                            fit_width(error.to_string(), room),
                            Style::default().fg(theme.error),
                        );
                    } else if self.is_global_only(field_idx) {
                        let x = value_x + display_value.width() + 2;
                        let room = (area.x as usize + area.width as usize).saturating_sub(x);
                        buf.set_string(
                            x as u16,
                            y,
                            fit_width(i18n::t().settings_global_only().to_string(), room),
                            Style::default().fg(theme.disabled),
                        );
                    }
                }
                ContentRow::ConnectionButtons
                | ContentRow::LspServerButtons
                | ContentRow::DebuggerButtons => {
                    let (labels, chosen) = self.page_buttons();
                    let spans = super::connection::page_button_spans(&labels, area.x as usize + 2);
                    for (index, (label, (x, _))) in labels.iter().zip(spans).enumerate() {
                        let style = if is_focused {
                            let style = Style::default().fg(theme.selected_fg);
                            if index == chosen {
                                style.add_modifier(Modifier::BOLD | Modifier::REVERSED)
                            } else {
                                style
                            }
                        } else if index == super::connection::DELETE {
                            Style::default().fg(theme.error)
                        } else {
                            Style::default().fg(theme.accented_fg)
                        };
                        buf.set_string(x as u16, y, label, style);
                    }
                }
                ContentRow::ConnectionAdd => {
                    let label = i18n::t().settings_ai_add_connection();
                    let style = if is_focused {
                        Style::default()
                            .fg(theme.selected_fg)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(theme.accented_fg)
                    };
                    buf.set_string(area.x + 2, y, label, style);
                }
                ContentRow::Connection(index) => {
                    let Some(name) = self.connection_name(index) else {
                        continue;
                    };
                    let connection = &self.config.ai.connections[&name];
                    // The one new sessions start on is marked, radio-style.
                    let mark = if self.config.ai.default_connection() == Some(name.as_str()) {
                        '●'
                    } else {
                        '○'
                    };
                    let focused_fg = |fg| {
                        if is_focused {
                            Style::default().fg(theme.selected_fg)
                        } else {
                            Style::default().fg(fg)
                        }
                    };
                    buf.set_string(
                        area.x + 2,
                        y,
                        fit_width(format!("{mark} {name}"), label_width),
                        focused_fg(theme.fg).add_modifier(if is_focused {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                    );
                    let kind = super::fields::provider_label(&connection.provider);
                    let summary = if connection.model.is_empty() {
                        kind
                    } else {
                        format!("{kind} · {}", connection.model)
                    };
                    let summary = fit_width(summary, max_value_width.saturating_sub(8));
                    buf.set_string(value_x as u16, y, &summary, focused_fg(theme.disabled));
                    if is_focused {
                        let del_x = (area.x as usize + area.width as usize).saturating_sub(6);
                        buf.set_string(
                            del_x as u16,
                            y,
                            "[Del]",
                            Style::default().fg(theme.accented_fg),
                        );
                    }
                }
                ContentRow::Debugger(index) => {
                    let Some(name) = super::debugger::DEBUGGERS.get(index) else {
                        continue;
                    };
                    let (label_style, summary_style) = if is_focused {
                        (
                            Style::default()
                                .fg(theme.selected_fg)
                                .add_modifier(Modifier::BOLD),
                            Style::default().fg(theme.selected_fg),
                        )
                    } else {
                        (
                            Style::default().fg(theme.fg),
                            Style::default().fg(theme.disabled),
                        )
                    };
                    buf.set_string(
                        area.x + 2,
                        y,
                        fit_width(format!("• {name}"), label_width),
                        label_style,
                    );
                    let summary = fit_width(self.debugger_summary(name), max_value_width);
                    buf.set_string(value_x as u16, y, &summary, summary_style);
                }
                ContentRow::Plugin(index) => {
                    let Some(name) = self.plugin_names.get(index) else {
                        continue;
                    };
                    let (label_style, value_style) = if is_focused {
                        (
                            Style::default()
                                .fg(theme.selected_fg)
                                .add_modifier(Modifier::BOLD),
                            Style::default().fg(theme.selected_fg),
                        )
                    } else {
                        (
                            Style::default().fg(theme.fg),
                            Style::default().fg(theme.accented_fg),
                        )
                    };
                    buf.set_string(
                        area.x + 2,
                        y,
                        fit_width(format!("🧩 {name}"), label_width),
                        label_style,
                    );
                    let summary = fit_width(self.plugin_summary(name), max_value_width);
                    buf.set_string(value_x as u16, y, &summary, value_style);
                }
                ContentRow::LspAddServer => {
                    let label = i18n::t().settings_lsp_add_server();
                    let style = if is_focused {
                        Style::default()
                            .fg(theme.selected_fg)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(theme.accented_fg)
                    };
                    buf.set_string(area.x + 2, y, label, style);
                }
                ContentRow::LspServer(server_idx) => {
                    if server_idx >= self.lsp_server_keys.len() {
                        continue;
                    }
                    let lang = &self.lsp_server_keys[server_idx];
                    let label_style = if is_focused {
                        Style::default()
                            .fg(theme.selected_fg)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(theme.fg)
                    };
                    let label = format!("• {}", lang);
                    buf.set_string(area.x + 2, y, &label, label_style);

                    if let Some(srv) = self.config.lsp.servers.get(lang) {
                        let cmd_info = format!("{} {}", srv.command, srv.args.join(" "));
                        let cmd_style = if is_focused {
                            Style::default().fg(theme.selected_fg)
                        } else {
                            Style::default().fg(theme.disabled)
                        };
                        let max_cmd = max_value_width.saturating_sub(12);
                        let display_cmd = fit_width(cmd_info, max_cmd);
                        buf.set_string(value_x as u16, y, &display_cmd, cmd_style);

                        let del_label = if is_focused { "[Del]" } else { "" };
                        let del_x = (area.x as usize + area.width as usize).saturating_sub(6);
                        buf.set_string(
                            del_x as u16,
                            y,
                            del_label,
                            Style::default().fg(theme.accented_fg),
                        );
                    }
                }
            }
        }

        // What a CLI agent's connection runs differently, under its page.
        if let Some(hint) = self.connection_hint() {
            let shown = rows.len().saturating_sub(self.content_scroll);
            let top = area.y as usize + shown + 1;
            let bottom = area.y as usize + area.height as usize;
            let width = area.width.saturating_sub(4) as usize;
            for (i, line) in wrap_words(hint, width).into_iter().enumerate() {
                let y = top + i;
                if y >= bottom {
                    break;
                }
                buf.set_string(
                    area.x + 2,
                    y as u16,
                    line,
                    Style::default().fg(theme.disabled),
                );
            }
        }

        self.last_content_area = Some(area);
    }

    /// Format a field value for display, with visual indicators.
    fn format_field_value(&self, desc: &FieldDescriptor, index: usize) -> String {
        let raw = self.field_value(index);
        match desc.field_type {
            FieldType::Bool => termide_ui::checkbox(raw == "true").to_string(),
            FieldType::Enum => {
                format!("< {} >", raw)
            }
            FieldType::OptionalText => raw,
            _ => raw,
        }
    }
}

/// Lay out a binding's keys in `width` columns starting at `x`, optionally
/// ending with the `[+]` button.
///
/// Keys are separated by `, `; the button by a plain space, so it reads as a
/// button next to the list rather than one more key in it.
///
/// The row is right-anchored: when the keys do not all fit, the earliest ones
/// are dropped so the newest alternatives and the `+` slot stay visible —
/// those are what the user has just been working on. The slot under
/// `selected` is never dropped; if keeping the tail would push it off, the
/// window slides left and the tail is cut instead. `selected` may be
/// `keys.len()`, which is the `+` slot.
fn kb_row_layout(
    keys: &[String],
    x: u16,
    width: usize,
    selected: usize,
    show_add: bool,
) -> Vec<KbSlot> {
    const SEP: &str = ", ";
    const ADD_SEP: &str = " ";

    let mut texts: Vec<(&str, Option<usize>)> = keys
        .iter()
        .enumerate()
        .map(|(i, k)| (k.as_str(), Some(i)))
        .collect();
    if show_add {
        texts.push((KB_ADD_BUTTON, None));
    }
    if texts.is_empty() || width == 0 {
        return Vec::new();
    }

    let width_of = |index: usize| UnicodeWidthStr::width(texts[index].0);
    // Columns between item `index` and the one before it.
    let lead_of = |index: usize| match texts[index].1 {
        Some(_) => SEP.width(),
        None => ADD_SEP.width(),
    };

    // Widest window ending at the last item that still fits.
    let mut first = texts.len() - 1;
    let mut used = width_of(first);
    while first > 0 {
        let cost = lead_of(first) + width_of(first - 1);
        if used + cost > width {
            break;
        }
        used += cost;
        first -= 1;
    }
    // The selected slot must be on screen even when that costs the tail.
    first = first.min(selected.min(texts.len() - 1));

    let mut slots = Vec::with_capacity(texts.len() - first);
    let mut col = x;
    for (index, &(text, key)) in texts.iter().enumerate().skip(first) {
        let own = UnicodeWidthStr::width(text);
        let lead = if index == first { 0 } else { lead_of(index) };
        if col as usize + lead + own > x as usize + width {
            break;
        }
        col += lead as u16;
        slots.push(KbSlot {
            key,
            span: (col, col + own as u16),
        });
        col += own as u16;
    }
    slots
}

/// The button closing the focused keybinding row; a click or `Enter` on it
/// captures a new alternative.
pub(super) const KB_ADD_BUTTON: &str = "[+]";

impl SettingsModal {
    fn render_keybindings(&mut self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        if area.height == 0 || area.width < 4 {
            return;
        }

        let list_y = area.y;
        let list_h = area.height.saturating_sub(1); // leave 1 row for hint

        let names = kb_binding_names(self.kb_section);
        let visible = list_h as usize;
        self.kb_visible = visible;
        if self.kb_cursor < self.kb_scroll {
            self.kb_scroll = self.kb_cursor;
        }
        if visible > 0 && self.kb_cursor >= self.kb_scroll + visible {
            self.kb_scroll = self.kb_cursor - visible + 1;
        }

        let label_width = 28.min(area.width as usize / 2);
        let val_x = area.x + 2 + label_width as u16;
        let val_width = (area.x + area.width).saturating_sub(val_x) as usize;

        // The drawn slots are recorded per binding index, not per screen row,
        // so a click resolves against the row it was drawn on even if the list
        // scrolled between the frame and the click.
        self.kb_rows.clear();

        for row in 0..visible {
            let idx = self.kb_scroll + row;
            if idx >= names.len() {
                break;
            }
            let y = list_y + row as u16;
            let is_focused_row = self.focus == FocusArea::Content && self.kb_cursor == idx;
            let capturing = match self.kb_mode {
                KbMode::Bindings => None,
                KbMode::Capturing(target) if self.kb_cursor == idx => Some(target),
                KbMode::Capturing(_) => None,
            };

            if is_focused_row || capturing.is_some() {
                for x in area.x..area.x + area.width {
                    buf[(x, y)]
                        .set_style(Style::default().bg(theme.selected_bg).fg(theme.selected_fg));
                }
            }

            let name = names[idx];
            let label_style = if is_focused_row || capturing.is_some() {
                Style::default()
                    .fg(theme.selected_fg)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.fg)
            };
            let display_name = fit_width(name.to_string(), label_width);
            buf.set_string(area.x + 2, y, &display_name, label_style);

            let keys = kb_keys_of(&self.config, self.kb_section, name);
            // The `+` slot belongs to the focused row only. While a key is
            // being captured the row keeps showing its current keys, so
            // replacing one does not hide the others. The slot the captured key
            // lands on — the `+` to append, the key itself to replace — is
            // drawn in the warning colour, so what a keystroke will do is
            // visible without reading the hint line.
            let show_add = is_focused_row;
            let selected = match capturing {
                Some(KbCapture::Append) => keys.len(),
                Some(KbCapture::Replace(i)) => i,
                None => self.kb_key_cursor.min(keys.len()),
            };

            let mut drawn: KbRow = Vec::new();
            let mut prev_end: Option<u16> = None;
            for slot in kb_row_layout(&keys, val_x, val_width, selected, show_add) {
                let (start, end) = slot.span;
                // The layout reserves room for the separator between items;
                // drawing it here keeps each span pointing at its key alone,
                // which is what a click has to hit.
                if let Some(prev) = prev_end {
                    buf.set_string(
                        prev,
                        y,
                        if slot.key.is_some() { ", " } else { " " },
                        Style::default().fg(if is_focused_row || capturing.is_some() {
                            theme.selected_fg
                        } else {
                            theme.disabled
                        }),
                    );
                }
                let text = match slot.key {
                    Some(i) => keys[i].as_str(),
                    None => KB_ADD_BUTTON,
                };
                let style = match (slot.key, capturing) {
                    // The `[+]` under an Append capture is the slot being filled.
                    (None, Some(KbCapture::Append)) => Style::default()
                        .fg(theme.warning)
                        .add_modifier(Modifier::BOLD),
                    // Under the cursor the button is inverted like a selected key.
                    (None, None) if self.kb_key_cursor >= keys.len() => Style::default()
                        .fg(theme.selected_fg)
                        .add_modifier(Modifier::BOLD | Modifier::REVERSED),
                    (None, _) => Style::default()
                        .fg(theme.selected_fg)
                        .add_modifier(Modifier::BOLD),
                    // Only the key the captured chord will overwrite takes the
                    // warning colour; the rest of the row stays as it was, so
                    // the user can see which alternative is about to change.
                    (Some(i), Some(KbCapture::Replace(r))) if i == r => Style::default()
                        .fg(theme.warning)
                        .add_modifier(Modifier::BOLD),
                    (Some(i), None) if is_focused_row && i == self.kb_key_cursor => {
                        // Inverted again on the already-inverted row, the way the
                        // connection buttons mark their chosen one.
                        Style::default()
                            .fg(theme.selected_fg)
                            .add_modifier(Modifier::BOLD | Modifier::REVERSED)
                    }
                    (Some(_), _) if is_focused_row || capturing.is_some() => {
                        Style::default().fg(theme.selected_fg)
                    }
                    (Some(_), _) => Style::default().fg(theme.accented_fg),
                };
                buf.set_string(start, y, text, style);
                prev_end = Some(end);
                drawn.push(slot);
            }
            if !drawn.is_empty() {
                self.kb_rows.push((idx, drawn));
            }
        }

        // Hint line at the bottom of the area. If there is a fresh
        // capture message (e.g. conflict warning), show it instead of
        // the static hint — it's more actionable.
        let hint_y = area.y + area.height - 1;
        let it = i18n::t();
        if let Some(msg) = &self.kb_capture_message {
            buf.set_string(area.x + 2, hint_y, msg, Style::default().fg(theme.warning));
        } else {
            let hint = match self.kb_mode {
                KbMode::Bindings => it.settings_kb_hint_bindings(),
                KbMode::Capturing(KbCapture::Append) => it.settings_kb_hint_capturing(),
                KbMode::Capturing(KbCapture::Replace(_)) => it.settings_kb_hint_capturing_replace(),
            };
            buf.set_string(
                area.x + 2,
                hint_y,
                hint,
                Style::default().fg(theme.disabled),
            );
        }
    }
}
impl SettingsModal {
    /// Draw the open enum dropdown over the form.
    ///
    /// Anchored under the field it belongs to, and flipped above it when there
    /// is no room below, so the list never runs off the modal.
    pub(super) fn render_enum_picker(&mut self, content: Rect, buf: &mut Buffer, theme: &Theme) {
        let Some(picker) = self.enum_picker.clone() else {
            return;
        };
        let Some(options) = self.enum_options_for(picker.field_index) else {
            self.enum_picker = None;
            return;
        };
        let Some(inner) = self.last_content_area else {
            return;
        };

        // Row the field occupies on screen, so the list can hang off it.
        let row_index = self
            .content_rows()
            .iter()
            .position(|row| matches!(row, ContentRow::Field(i) if *i == picker.field_index));
        let Some(row_index) = row_index else {
            return;
        };
        let field_y = inner.y as usize + row_index.saturating_sub(self.content_scroll);

        let visible = ENUM_PICKER_MAX_VISIBLE.min(options.labels.len());
        let height = visible as u16 + 2; // borders

        // The longest label whole: the borders, " ● " before it and a space
        // after it to match.
        let width = options
            .labels
            .iter()
            .map(|l| l.width())
            .max()
            .unwrap_or(10)
            .max(12) as u16
            + 6;
        let width = width.min(inner.width.max(12));

        // Below the field if it fits, above it otherwise.
        let below_y = field_y as u16 + 1;
        let y = if below_y + height <= content.y + content.height {
            below_y
        } else {
            (field_y as u16).saturating_sub(height)
        };
        // Aligned with the value column the form uses, so the list drops out
        // of the value it replaces rather than out of the label.
        let value_column = 2 + label_column_width(self.active_tab, inner.width) as u16;
        let x = inner.x + value_column.min(inner.width.saturating_sub(width));
        let rect = Rect::new(x, y, width, height);

        Clear.render(rect, buf);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme.accented_fg))
            .style(Style::default().bg(theme.bg));
        let list_area = block.inner(rect);
        block.render(rect, buf);

        for (line, option_index) in (picker.scroll..options.labels.len())
            .take(visible)
            .enumerate()
        {
            let selected = option_index == picker.cursor;
            let is_current = options.current == Some(option_index);
            let style = if selected {
                Style::default().fg(theme.bg).bg(theme.accented_fg)
            } else {
                Style::default().fg(theme.fg).bg(theme.bg)
            };
            // A dot marks the value actually stored, which is not the same as
            // the one under the cursor while the user is browsing.
            let marker = if is_current { "●" } else { " " };
            let label = format!(" {marker} {}", options.labels[option_index]);
            let padded = format!("{label:<width$}", width = list_area.width as usize);
            buf.set_stringn(
                list_area.x,
                list_area.y + line as u16,
                padded,
                list_area.width as usize,
                style,
            );
        }

        if let Some(picker) = self.enum_picker.as_mut() {
            picker.area = Some(rect);
        }
    }
}

#[cfg(test)]
mod label_column_tests {
    use super::*;

    /// Values must not butt up against the longest label — "Resource monitor
    /// interval (ms)" is 31 columns and used to render as
    /// `…interval (ms)2000` once the column was measured rather than fixed.
    #[test]
    fn the_longest_label_still_leaves_a_gap() {
        for tab in [
            SettingsTab::General,
            SettingsTab::Editor,
            SettingsTab::FileManager,
            SettingsTab::Terminal,
            SettingsTab::Lsp,
            SettingsTab::Debug,
            SettingsTab::Logging,
            SettingsTab::Vfs,
        ] {
            let width = label_column_width(tab, 100);
            let widest = fields_for_tab(tab)
                .iter()
                .map(|d| d.label.width())
                .max()
                .unwrap_or(0);
            assert!(
                width > widest,
                "{tab:?}: column {width} must exceed the longest label {widest}"
            );
        }
    }

    /// A narrow modal must not let labels eat the values.
    #[test]
    fn the_column_is_capped_on_narrow_layouts() {
        let width = label_column_width(SettingsTab::General, 40);
        assert!(width <= 40 - 12, "got {width}");
    }

    /// At the widths this modal actually opens at, the gap must survive the
    /// cap — this is what failed in practice while the unit test passed at
    /// width 100.
    #[test]
    fn the_gap_survives_realistic_widths() {
        let widest = fields_for_tab(SettingsTab::General)
            .iter()
            .map(|d| d.label.width())
            .max()
            .unwrap_or(0);

        for area in [56u16, 60, 62, 70, 80, 100] {
            let width = label_column_width(SettingsTab::General, area);
            assert!(
                width > widest,
                "area {area}: column {width} leaves no gap after a {widest}-column label"
            );
        }
    }

    /// A CJK label too long for its column is cut by screen columns: cut by
    /// characters it ran twice as wide, into its value.
    #[test]
    fn a_wide_label_stops_short_of_its_value() {
        use crate::Modal;
        use termide_config::Config;
        // The language is the process's: put English back, even on a panic,
        // or the tests run after this one draw Chinese.
        struct RestoreLang;
        impl Drop for RestoreLang {
            fn drop(&mut self) {
                let _ = termide_i18n::set_language("en");
            }
        }
        let _restore = RestoreLang;
        termide_i18n::set_language("zh").unwrap();
        let mut modal = SettingsModal::new(Config::default(), Config::default(), false);
        let area = Rect::new(0, 0, 48, 40);
        let mut buf = Buffer::empty(area);
        modal.render(area, &mut buf, &termide_theme::Theme::default());
        // The cells of row `y` from column `x` on, as text.
        let from =
            |x: u16, y: u16| -> String { (x..area.width).map(|x| buf[(x, y)].symbol()).collect() };
        // "Option 作为 Alt（macOS）" does not fit the column: it ends in `…`
        // a blank column before its value.
        let (x, y) = (0..area.height)
            .flat_map(|y| (0..area.width).map(move |x| (x, y)))
            .find(|&(x, y)| from(x, y).starts_with("Option"))
            .expect("the Option-as-Alt row is shown");
        let row = from(x, y);
        let cut = row.find('…').unwrap_or_else(|| panic!("not cut: {row}"));
        assert!(
            row[cut + '…'.len_utf8()..].starts_with(" ["),
            "the label runs into its value: {row}"
        );
    }

    #[test]
    fn a_long_value_is_cut_by_width_not_bytes() {
        // A byte cut at column 40 would land inside a Cyrillic letter.
        let value = "< ask — спрашивать перед каждым изменением и командой >".to_string();
        let cut = fit_width(value.clone(), 40);
        assert!(cut.ends_with('…'), "{cut}");
        assert!(UnicodeWidthStr::width(cut.as_str()) <= 40, "{cut}");
        // A value that fits is left as it is.
        assert_eq!(fit_width("ask".into(), 40), "ask");
    }
}

#[cfg(test)]
mod kb_row_layout_tests {
    use super::*;

    /// A narrow value column cuts the earliest alternatives, never the key
    /// under the cursor. When keeping the tail would push the selected key
    /// off, the window slides left and the tail — the `+` included — is cut
    /// instead; the key being acted on is what matters.
    #[test]
    fn a_narrow_row_keeps_the_selected_key() {
        // "Alt+W, Alt+X, F10" is 17 columns; 12 hold only part of it.
        let keys: Vec<String> = ["Alt+W", "Alt+X", "F10"]
            .iter()
            .map(|k| k.to_string())
            .collect();

        let wide = kb_row_layout(&keys, 0, 40, 0, true);
        assert_eq!(wide.len(), 4, "three keys and the + slot");

        // Cursor on the first key: it is kept, the tail is cut.
        let head = kb_row_layout(&keys, 0, 12, 0, true);
        assert_eq!(
            head.iter().map(|s| s.key).collect::<Vec<_>>(),
            vec![Some(0), Some(1)],
            "the selected key survives, the tail is cut: {head:?}"
        );

        // Cursor on the last key: the tail, and with it the + slot, survive.
        let tail = kb_row_layout(&keys, 0, 12, 2, true);
        assert_eq!(
            tail.iter().map(|s| s.key).collect::<Vec<_>>(),
            vec![Some(2), None],
            "with the cursor on the last key, the earlier ones are cut"
        );

        // The + slot is kept whenever there is room for it.
        let add = kb_row_layout(&keys, 0, 40, 3, true);
        assert!(add.iter().any(|s| s.key.is_none()), "the + slot is drawn");
    }
}
