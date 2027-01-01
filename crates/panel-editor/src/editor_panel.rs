//! Panel trait implementation for Editor.
//!
//! This module is the integration point between the editor and the app's
//! panel framework: lifecycle hooks (prepare_render, render, tick),
//! input dispatch (handle_key, handle_mouse, handle_scroll), and the
//! cross-panel command bus (handle_command).

use std::path::PathBuf;
use std::sync::Arc;

use ratatui::{buffer::Buffer, layout::Rect};

use termide_config::Config;
use termide_core::{
    CommandResult, Panel, PanelCommand, PanelEvent, PanelState, RenderContext, SegmentKind,
    StatusSegment, WidthPreference,
};
use termide_i18n::t;
use termide_modal::{ActiveModal, InputModal};
use termide_state::PendingAction;
use termide_theme::Theme;

use crate::keyboard;
use crate::{
    CLEAR_BREAKPOINTS_ACTION, CONFIGURE_DEBUG_ACTION, FOLD_ALL_ACTION,
    RESTART_LANGUAGE_SERVER_ACTION, REVERT_CHANGE_ACTION, SEND_TO_AGENT_ACTION,
    STAGE_CHANGE_ACTION, START_DEBUG_ACTION, UNFOLD_ALL_ACTION, UNSTAGE_CHANGE_ACTION,
};

use super::{build_editor_hotkey_table, Editor};

impl Editor {
    /// `Ctrl+E` or a click on `Edit:`, as events: the app asks about unsaved
    /// work before editing turns off over it.
    fn toggle_edit_events(&mut self) -> Vec<PanelEvent> {
        if self.toggle_read_only() {
            if let Some(path) = self.file_path() {
                return vec![PanelEvent::StopEditingUnsaved(path.to_path_buf())];
            }
        }
        if let Some(message) = self.status_message.take() {
            return vec![
                PanelEvent::SetStatusMessage {
                    message,
                    is_error: true,
                },
                PanelEvent::NeedsRedraw,
            ];
        }
        vec![PanelEvent::NeedsRedraw]
    }

    /// Apply a config-defined keyword highlighter when this file's extension
    /// has no tree-sitter grammar (e.g. an in-development language). Tree-sitter
    /// grammars always win; a no-match clears any previous custom syntax.
    fn sync_custom_highlight(&mut self, config: &Config) {
        let title_path = std::path::Path::new(&self.file_state.title);
        let custom = if termide_highlight::detect_language(title_path).is_some() {
            None
        } else if let Some(ext) = title_path.extension().and_then(|e| e.to_str()) {
            config
                .highlight
                .custom_languages
                .iter()
                .find(|l| l.extensions.iter().any(|e| e == ext))
                .map(|l| {
                    termide_highlight::KeywordSyntax::new(
                        l.name.clone(),
                        l.line_comment.clone(),
                        l.block_comment.clone(),
                        l.keywords.clone(),
                        l.types.clone(),
                    )
                })
        } else {
            None
        };
        self.render_cache.highlight.set_custom_syntax(custom);
    }

    /// The swap event when this editor holds a previewable source file
    /// (Markdown, Mermaid, HTML or CSV). Used to make the view/edit toggle (Ctrl+E / Edit
    /// chip) swap to the rendered view instead of flipping read-only.
    fn preview_swap_event(&self) -> Option<PanelEvent> {
        let path = self.file_path()?;
        let ext = path
            .extension()
            .and_then(|e| e.to_str())?
            .to_ascii_lowercase();
        match ext.as_str() {
            "md" | "markdown" => Some(PanelEvent::SwapActiveToMarkdown(path.to_path_buf())),
            "mmd" | "mermaid" => Some(PanelEvent::SwapActiveToMermaid(path.to_path_buf())),
            "html" | "htm" => Some(PanelEvent::SwapActiveToHtml(path.to_path_buf())),
            "csv" | "tsv" => Some(PanelEvent::SwapActiveToCsv(path.to_path_buf())),
            _ => None,
        }
    }
}

impl Panel for Editor {
    fn name(&self) -> &'static str {
        "editor"
    }

    fn width_preference(&self) -> WidthPreference {
        WidthPreference::PreferWide
    }

    fn title(&self) -> String {
        use termide_config::constants::spinner_frame;

        let modified = if self.buffer.is_modified() { "*" } else { "" };

        let external_change = if self.file_state.external_change_detected {
            format!(" [{}]", termide_i18n::t().editor_title_changed_on_disk())
        } else {
            String::new()
        };

        let search_info = if let Some(ref search) = self.search.state {
            if search.is_active() {
                let current = search.current_match.map(|i| i + 1).unwrap_or(0);
                let total = search.match_count();
                if total > 0 {
                    format!(" [{}]", t().editor_search_match_info(current, total))
                } else {
                    format!(" [{}]", t().editor_search_no_matches())
                }
            } else {
                String::new()
            }
        } else {
            String::new()
        };

        // Upload spinner (takes priority over LSP spinner)
        let upload_indicator = if self.file_state.uploading {
            format!("{} ", spinner_frame())
        } else {
            String::new()
        };

        // LSP loading spinner (only if not uploading)
        let lsp_indicator = if !self.file_state.uploading && self.lsp.server_loading {
            format!("{} ", spinner_frame())
        } else {
            String::new()
        };

        // LSP status text (shown after filename)
        let lsp_status = self
            .lsp
            .server_status_text
            .as_ref()
            .map(|s| format!(" ({})", s))
            .unwrap_or_default();

        format!(
            "{}{}{}{}{}{}{}",
            upload_indicator,
            lsp_indicator,
            self.file_state.title,
            modified,
            lsp_status,
            external_change,
            search_info
        )
    }

    fn prepare_render(&mut self, theme: &Theme, config: &Arc<Config>) {
        self.render_cache.theme = *theme;
        self.render_cache.config = Arc::clone(config);

        // Sync EditorConfig with global Config.editor settings
        // This ensures runtime config changes are applied to the editor
        self.config.word_wrap = config.editor.word_wrap;
        // Per-editor tab_size override wins over the global config, so a user
        // picking a different size via the status bar survives the per-frame
        // resync.
        self.config.tab_size = self.tab_size_override.unwrap_or(config.editor.tab_size);
        self.config.auto_indent = config.editor.auto_indent;
        self.config.auto_close_brackets = config.editor.auto_close_brackets;
        self.git.blame_enabled = config.editor.show_blame;

        // Sync highlight cache with theme's code palette and default foreground color
        self.render_cache
            .highlight
            .set_palette(termide_highlight::syntax_palette(
                theme.syntax,
                theme.is_light_theme(),
            ));
        self.render_cache.highlight.set_default_fg(theme.fg);

        if self.last_config.changed(config) {
            self.hotkeys = build_editor_hotkey_table(config);
            self.sync_custom_highlight(config);
        }
    }

    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext) {
        // Use cached theme and config (updated by app layer before rendering)
        let theme = self.render_cache.theme;
        let config = self.render_cache.config.clone();

        // Dock the inline find/replace bar at the BOTTOM, where every input in
        // termide lives, with a pseudographic separator above it, shrinking the
        // content area so the viewport/scroll/mouse math see the reduced height.
        let mut content_area = area;
        if let Some(mut bar) = self.find_bar.take() {
            let bar_h = bar.height().min(area.height);
            let bar_area = Rect {
                x: area.x,
                y: area.y + area.height - bar_h,
                width: area.width,
                height: bar_h,
            };
            let active = !self.find_bar_focus_buffer;
            bar.render(bar_area, buf, &theme, active);
            self.find_bar = Some(bar);

            // The bar draws its own titled top border, which is the divider.
            content_area = Rect {
                x: area.x,
                y: area.y,
                width: area.width,
                height: area.height.saturating_sub(bar_h),
            };
        }

        self.render_content(
            content_area,
            buf,
            &theme,
            &config,
            ctx.is_focused,
            ctx.border_right_x,
        );

        // Language picker overlay (drawn last, over the content).
        if self.syntax_picker.is_some() {
            let colors = termide_core::ThemeColors::from(&theme);
            if let Some(picker) = self.syntax_picker.as_mut() {
                picker.render(area, buf, &colors);
            }
        }
    }

    fn handle_key(&mut self, chord: termide_core::KeyChord) -> Vec<PanelEvent> {
        // An edit would leave the light on other text.
        self.input.hovered_link = None;
        let events = self.dispatch_key(chord);
        // Edits move breakpoints; keep the store in step.
        self.sync_breakpoints();
        events
    }

    fn handle_mouse(
        &mut self,
        mouse: crossterm::event::MouseEvent,
        panel_area: Rect,
    ) -> Vec<PanelEvent> {
        let events = self.dispatch_mouse(mouse, panel_area);
        self.sync_breakpoints();
        events
    }

    fn handle_scroll(&mut self, delta: i32, _panel_area: Rect) -> Vec<PanelEvent> {
        // The language picker owns the wheel while open (the host forwards
        // coalesced scroll via this path, not handle_mouse).
        if let Some(picker) = self.syntax_picker.as_mut() {
            picker.scroll(delta);
            return vec![PanelEvent::NeedsRedraw];
        }
        let lines = delta.unsigned_abs() as usize * 3; // 3 lines per scroll unit
        if delta < 0 {
            // Scroll up - check popups first
            if let Some(ref mut popup) = self.lsp.completion_popup {
                popup.scroll_up(lines);
                return vec![];
            }
            if let Some(ref mut popup) = self.lsp.hover_popup {
                popup.scroll_up(lines);
                return vec![];
            }
            // No popup - scroll editor by visual rows (accounts for word wrap)
            self.scroll_visual_rows_up(lines);
        } else {
            // Scroll down - check popups first
            if let Some(ref mut popup) = self.lsp.completion_popup {
                popup.scroll_down(lines);
                return vec![];
            }
            if let Some(ref mut popup) = self.lsp.hover_popup {
                popup.scroll_down(lines);
                return vec![];
            }
            // No popup - scroll editor by visual rows (accounts for word wrap)
            self.scroll_visual_rows_down(lines);
        }
        self.scroll_follows_cursor = false;
        vec![]
    }

    fn busy(&self) -> Option<(&str, std::time::Instant)> {
        self.git.line_op.as_ref().map(|op| (op.label, op.started))
    }

    fn tick(&mut self) -> Vec<PanelEvent> {
        // A line action the user started lands even in a collapsed panel.
        if let Some(events) = self.poll_line_op() {
            return events;
        }
        // Skip background work when panel is collapsed (stale)
        if self.is_stale {
            return vec![];
        }

        // Handle auto-scroll during selection drag
        if self.tick_auto_scroll() {
            return vec![PanelEvent::NeedsRedraw];
        }

        // Keep redrawing while spinner is animating (upload or LSP loading)
        if self.file_state.uploading || self.lsp.server_loading {
            return vec![PanelEvent::NeedsRedraw];
        }

        // Check if async blame data arrived
        if self.git.poll_blame() {
            return vec![PanelEvent::NeedsRedraw];
        }

        vec![]
    }

    fn status_segments(&self) -> Vec<StatusSegment> {
        let t = t();
        let info = self.get_editor_info();
        // Uniform `Label: value` fields in a stable order: mode toggles
        // (View/Edit) come first with a fixed width so toggling them never
        // shifts anything to their right; shared info follows; the
        // variable-width Pos sits last so cursor movement can't move a clicker.
        // Each field is a dimmed `Label:` plus its value; clickable values are
        // bold (Active) and carry the action on both segments so the whole
        // field is a click target, info values are plain (Value).
        let sep = || StatusSegment::new(" │ ", SegmentKind::Label);
        // Labels come translated with their colon ("View:", "Vue :").
        let clickable = |label: &str, value: String, action: &'static str| {
            [
                StatusSegment::clickable(format!("{label} "), SegmentKind::Label, action),
                StatusSegment::clickable(value, SegmentKind::Active, action),
            ]
        };
        let info_field = |label: &str, value: String| {
            [
                StatusSegment::new(format!("{label} "), SegmentKind::Label),
                StatusSegment::new(value, SegmentKind::Value),
            ]
        };

        let mut s = vec![StatusSegment::new(" ", SegmentKind::Label)];
        // View: Text — clicking swaps to the hex viewer.
        s.extend(clickable(
            t.status_view(),
            t.status_view_text().to_string(),
            "to_hex",
        ));
        s.push(sep());
        // Edit: Yes/No — read-only toggle; the shorter word is padded to the
        // longer one so the width stays stable.
        let (yes, no) = (t.ui_yes(), t.ui_no());
        let width = termide_ui::str_display_width(yes).max(termide_ui::str_display_width(no));
        let edit = if info.read_only { no } else { yes };
        let pad = width - termide_ui::str_display_width(edit);
        s.extend(clickable(
            t.status_edit(),
            format!("{edit}{}", " ".repeat(pad)),
            "toggle_edit",
        ));
        s.push(sep());
        let ftype = if info.syntax_highlighting {
            info.file_type.clone()
        } else {
            t.status_plain_text().to_string()
        };
        s.extend(clickable(t.status_highlight(), ftype, "pick_syntax"));
        s.push(sep());
        s.extend(clickable(
            t.status_tab(),
            info.tab_size.to_string(),
            "tab_size",
        ));
        s.push(sep());
        s.extend(info_field(t.status_eol(), info.line_ending.clone()));
        s.push(sep());
        s.extend(info_field(t.status_encoding(), info.encoding.clone()));
        s.push(sep());
        s.extend(clickable(
            t.status_pos(),
            format!("{}:{}", info.line, info.column),
            "goto_line",
        ));
        if let Some(m) = info.vim_mode {
            s.push(sep());
            s.push(StatusSegment::new(m.to_string(), SegmentKind::Warn));
        }
        s
    }

    fn context_menu_items(&self) -> Vec<(String, String)> {
        let t = t();
        let mut items = Vec::new();
        // The changes on the lines under the cursor come first: the menu is
        // where they are reached without a key of their own.
        let (unstaged, staged) = self.change_actions();
        if unstaged {
            items.push((
                t.help_desc_stage_change().to_string(),
                STAGE_CHANGE_ACTION.into(),
            ));
        }
        if staged {
            items.push((
                t.help_desc_unstage_change().to_string(),
                UNSTAGE_CHANGE_ACTION.into(),
            ));
        }
        if unstaged && !self.config.read_only {
            items.push((
                t.help_desc_revert_change().to_string(),
                REVERT_CHANGE_ACTION.into(),
            ));
        }
        if self.selection.as_ref().is_some_and(|s| !s.is_empty()) {
            items.push((
                t.help_desc_send_to_agent().to_string(),
                SEND_TO_AGENT_ACTION.into(),
            ));
        }
        items.push((t.help_desc_fold_all().to_string(), FOLD_ALL_ACTION.into()));
        if self.has_folds() {
            items.push((
                t.help_desc_unfold_all().to_string(),
                UNFOLD_ALL_ACTION.into(),
            ));
        }
        items.extend([
            (
                t.menu_view_as_diagram().to_string(),
                "view_as_diagram".into(),
            ),
            (
                t.help_desc_start_debug().to_string(),
                START_DEBUG_ACTION.into(),
            ),
            (
                t.help_desc_configure_debug().to_string(),
                CONFIGURE_DEBUG_ACTION.into(),
            ),
            (
                t.help_desc_clear_breakpoints().to_string(),
                CLEAR_BREAKPOINTS_ACTION.into(),
            ),
        ]);
        if (self.lsp.enabled || self.lsp.server_start_failed) && self.file_path().is_some() {
            items.push((
                t.lsp_restart_server().to_string(),
                RESTART_LANGUAGE_SERVER_ACTION.into(),
            ));
        }
        items
    }

    fn handle_status_action(&mut self, action: &str) -> Vec<PanelEvent> {
        match action {
            "goto_line" => {
                let modal =
                    InputModal::with_default(t().editor_goto_line_title(), "", String::new());
                self.modal_request =
                    Some((PendingAction::GotoLine, ActiveModal::Input(Box::new(modal))));
                vec![]
            }
            "tab_size" => {
                let t = t();
                let modal = InputModal::with_default(
                    t.status_tab_modal_title(),
                    "",
                    self.config.tab_size.to_string(),
                );
                self.modal_request = Some((
                    PendingAction::ChangeEditorTabSize,
                    ActiveModal::Input(Box::new(modal)),
                ));
                vec![]
            }
            "pick_syntax" => {
                self.open_language_picker();
                vec![PanelEvent::NeedsRedraw]
            }
            "toggle_edit" => {
                if let Some(ev) = self.preview_swap_event() {
                    if self.buffer_is_modified() {
                        return vec![PanelEvent::ShowMessage(
                            t().editor_save_before_preview().to_string(),
                        )];
                    }
                    return vec![ev];
                }
                self.toggle_edit_events()
            }
            "to_hex" => {
                if let Some(path) = self.file_path().map(|p| p.to_path_buf()) {
                    if self.buffer_is_modified() {
                        vec![PanelEvent::ShowMessage(
                            t().editor_save_before_hex().to_string(),
                        )]
                    } else {
                        vec![PanelEvent::SwapActiveToHex(path)]
                    }
                } else {
                    vec![]
                }
            }
            START_DEBUG_ACTION => {
                let file = self.file_path().map(|p| p.to_path_buf());
                vec![PanelEvent::StartDebug { file }]
            }
            CONFIGURE_DEBUG_ACTION => {
                let file = self.file_path().map(|p| p.to_path_buf());
                vec![PanelEvent::ConfigureDebug { file }]
            }
            CLEAR_BREAKPOINTS_ACTION => vec![PanelEvent::ClearBreakpoints],
            STAGE_CHANGE_ACTION => self.stage_change(),
            UNSTAGE_CHANGE_ACTION => self.unstage_change(),
            REVERT_CHANGE_ACTION => self.revert_change(),
            SEND_TO_AGENT_ACTION => self.send_to_agent(),
            FOLD_ALL_ACTION => {
                self.fold_all();
                vec![PanelEvent::NeedsRedraw]
            }
            UNFOLD_ALL_ACTION => {
                self.unfold_all();
                vec![PanelEvent::NeedsRedraw]
            }
            RESTART_LANGUAGE_SERVER_ACTION => match self.file_path() {
                Some(file) => vec![PanelEvent::RestartLanguageServer {
                    file: file.to_path_buf(),
                }],
                None => vec![],
            },
            "view_as_diagram" => {
                let source = self.buffer.text();
                let language = self
                    .render_cache
                    .highlight
                    .current_syntax()
                    .map(|s| s.to_string());
                let file_path = self.file_path().map(|p| p.to_path_buf());
                if let Some(mermaid) = crate::diagram::generate_class_diagram(
                    &source,
                    language.as_deref(),
                    file_path.as_deref(),
                ) {
                    let temp_path = std::env::temp_dir().join(format!(
                        "termide-diagram-{}-{}.mmd",
                        std::process::id(),
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_nanos()
                    ));
                    if std::fs::write(&temp_path, &mermaid).is_ok() {
                        return vec![PanelEvent::SwapActiveToMermaid(temp_path)];
                    }
                }
                vec![PanelEvent::ShowMessage(
                    t().status_no_diagram_symbols().to_string(),
                )]
            }
            _ => vec![],
        }
    }

    fn handle_command(&mut self, cmd: PanelCommand<'_>) -> CommandResult {
        if let Some(result) = self.find_bar_clipboard(&cmd) {
            return result;
        }
        match cmd {
            PanelCommand::OnGitUpdate { repo_paths } => {
                if let Some(file_path) = self.file_path() {
                    // Check if any updated repo contains this file
                    if repo_paths.iter().any(|repo| file_path.starts_with(repo)) {
                        self.update_git_diff();
                        return CommandResult::NeedsRedraw(true);
                    }
                }
                CommandResult::NeedsRedraw(false)
            }
            PanelCommand::CheckPendingGitDiff => {
                self.check_pending_git_diff_update();
                CommandResult::None
            }
            PanelCommand::CheckGitDiffReceiver => {
                let needs_redraw = self.check_git_diff_receiver();
                CommandResult::NeedsRedraw(needs_redraw)
            }
            PanelCommand::GetFsWatchInfo => {
                // For Editor, return file path info for watcher registration
                let file_path = self.file_path().map(|p| p.to_path_buf());
                if let Some(ref file_path) = file_path {
                    let repo_root = self.get_or_compute_repo_root().cloned();
                    let current_path = file_path
                        .parent()
                        .map(|p| p.to_path_buf())
                        .unwrap_or_else(|| PathBuf::from("/"));
                    CommandResult::FsWatchInfo {
                        watched_root: repo_root,
                        current_path,
                        is_git_repo: self
                            .git
                            .cached_repo_root
                            .as_ref()
                            .is_some_and(|r| r.is_some()),
                    }
                } else {
                    CommandResult::None
                }
            }
            PanelCommand::OnFsUpdate { changed_path } => {
                if let Some(file_path) = self.file_path() {
                    // Check for exact file match or directory containing the file
                    let file_changed =
                        changed_path == file_path || changed_path.parent() == file_path.parent();

                    if file_changed {
                        self.update_git_diff();
                        self.check_external_modification();
                        self.follow_disk_permissions();
                        return CommandResult::NeedsRedraw(true);
                    }
                }
                CommandResult::NeedsRedraw(false)
            }
            // Sent to every panel after a git fetch, pull or push: follow the
            // file as an external change does, never discarding unsaved work.
            PanelCommand::Reload => {
                self.update_git_diff();
                self.check_external_modification();
                CommandResult::NeedsRedraw(true)
            }
            PanelCommand::GetModificationStatus => CommandResult::ModificationStatus {
                is_modified: self.buffer.is_modified(),
                has_external_change: self.file_state.external_change_detected,
            },
            PanelCommand::MarkStale => {
                self.is_stale = true;
                CommandResult::None
            }
            PanelCommand::RefreshIfStale => {
                if self.is_stale {
                    self.is_stale = false;
                    self.check_external_modification();
                    self.follow_disk_permissions();
                    self.update_git_diff();
                    CommandResult::NeedsRedraw(true)
                } else {
                    CommandResult::None
                }
            }
            PanelCommand::Copy => {
                // An open hover popup takes the copy: its text — a signature,
                // a doc comment, an error message — is otherwise readable but
                // unreachable, and retyping it into a search engine is exactly
                // what people were doing instead.
                if self.copy_hover_to_clipboard() {
                    CommandResult::Handled(true)
                } else if self.selection.is_some() {
                    if let Err(e) = self.copy_to_clipboard() {
                        log::error!("Editor copy failed: {}", e);
                    }
                    CommandResult::Handled(true)
                } else {
                    CommandResult::Handled(false)
                }
            }
            PanelCommand::Cut => {
                if self.selection.is_some() {
                    if let Err(e) = self.cut_to_clipboard() {
                        log::error!("Editor cut failed: {}", e);
                    }
                    CommandResult::Handled(true)
                } else {
                    CommandResult::Handled(false)
                }
            }
            PanelCommand::Paste => {
                if let Err(e) = self.paste_from_clipboard() {
                    log::error!("Editor paste failed: {}", e);
                }
                CommandResult::Handled(true)
            }
            PanelCommand::PasteText { text } => {
                if let Err(e) = self.paste_text(&text) {
                    log::error!("Editor paste_text failed: {}", e);
                }
                CommandResult::None
            }
            PanelCommand::ProvideCredentials { .. } | PanelCommand::CancelCredentials { .. } => {
                CommandResult::Handled(false)
            }
            PanelCommand::GetScrollBars => CommandResult::ScrollBars(self.scrollbars),
            PanelCommand::SetScrollOffset { offset, .. } => {
                // The bar reports `viewport.top_line`, so a drag maps back to
                // a buffer line. Reset the intra-line wrap offset: the new top
                // line starts at its first visual row.
                let max_line = self.buffer.line_count().saturating_sub(1);
                self.viewport.top_line = offset.min(max_line);
                self.viewport.top_visual_row_offset = 0;
                // Detach the viewport from the cursor, exactly as wheel
                // scrolling does — otherwise the next render snaps the
                // viewport straight back to the cursor line and the content
                // never follows the thumb.
                self.scroll_follows_cursor = false;
                CommandResult::NeedsRedraw(true)
            }

            // Commands not applicable to Editor
            PanelCommand::SetFsWatchRoot { .. }
            | PanelCommand::SetHostFocus { .. }
            | PanelCommand::SetGitOperationInProgress { .. }
            | PanelCommand::SelectionMade { .. }
            | PanelCommand::ChecklistDone { .. }
            | PanelCommand::ChecklistButton { .. }
            | PanelCommand::InputSubmitted { .. }
            | PanelCommand::Confirmed { .. }
            | PanelCommand::UpdateRepoPaths { .. }
            | PanelCommand::ShowGitLog { .. }
            | PanelCommand::RefreshAiConnection => CommandResult::None,
        }
    }

    fn needs_close_confirmation(&self) -> Option<String> {
        if self.buffer.is_modified() {
            Some(termide_i18n::t().panel_close_unsaved_question().to_string())
        } else if self.file_state.external_change_detected {
            Some(
                termide_i18n::t()
                    .editor_close_external_question()
                    .to_string(),
            )
        } else {
            None
        }
    }

    fn captures_escape(&self) -> bool {
        // Capture Escape when the inline find bar is open, search is active,
        // popups are open, the language picker is open, vim is in INSERT mode
        // or waits on the rest of a command (Esc drops what it typed)
        self.syntax_picker.is_some()
            || self.find_bar.is_some()
            || self.search.state.is_some()
            || self.lsp.completion_popup.is_some()
            || self.lsp.hover_popup.is_some()
            || self
                .vim
                .as_ref()
                .map(|v| v.mode.is_insert() || v.has_pending())
                .unwrap_or(false)
    }

    fn to_state(&self, project_dir: &std::path::Path) -> Option<PanelState> {
        if let Some(path) = self.file_path() {
            // Named file - save its path, and its unsaved changes when it was
            // given a backup file for them (`ensure_unsaved_changes_backup`).
            // Empty content is a change like any other here.
            let unsaved_buffer_file = self
                .unsaved_buffer_file()
                .filter(|_| self.buffer_is_modified())
                .and_then(|filename| {
                    if self.backed_up.get() == Some(self.buffer.edit_version())
                        && termide_project::has_unsaved_buffer(project_dir, filename)
                    {
                        return Some(filename.to_string());
                    }
                    let content = self.buffer.text();
                    match termide_project::save_unsaved_buffer(project_dir, filename, &content) {
                        Ok(()) => {
                            self.backed_up.set(Some(self.buffer.edit_version()));
                            Some(filename.to_string())
                        }
                        Err(e) => {
                            log::warn!("Failed to save the unsaved changes: {e}");
                            termide_project::has_unsaved_buffer(project_dir, filename)
                                .then(|| filename.to_string())
                        }
                    }
                });
            let base = unsaved_buffer_file
                .is_some()
                .then(|| self.file_state.stamp())
                .flatten();
            Some(PanelState::Editor {
                path: Some(path.to_path_buf()),
                base,
                unsaved_buffer_file,
                remote: self
                    .file_state
                    .remote_path()
                    .map(|remote| termide_project::RemoteFile {
                        url: remote.to_url_string(),
                        modified: self.file_state.remote_mtime,
                    }),
            })
        } else if self.buffer_is_modified() {
            // Unnamed buffer with unsaved content - save to the project dir
            // ensure_unsaved_buffer_file() must be called before to_state()
            let filename = self.unsaved_buffer_file()?.to_string();

            let content = self.buffer.text();
            if content.trim().is_empty() {
                return None; // Don't save empty buffers
            }

            // Save content to the project directory
            if let Err(e) = termide_project::save_unsaved_buffer(project_dir, &filename, &content) {
                log::warn!("Failed to save unsaved buffer: {}", e);
                // The backup written before stays named, or the layout's
                // cleanup would delete it.
                if !termide_project::has_unsaved_buffer(project_dir, &filename) {
                    return None;
                }
            }

            Some(PanelState::Editor {
                path: None,
                unsaved_buffer_file: Some(filename),
                remote: None,
                base: None,
            })
        } else {
            // Unnamed buffer without changes - don't save
            None
        }
    }

    fn get_working_directory(&self) -> Option<PathBuf> {
        self.file_path()
            .and_then(|p| p.parent().map(|parent| parent.to_path_buf()))
    }

    fn command_context(&self) -> termide_core::CommandContext {
        // A remote file is edited through a temporary copy: no command
        // should run on that.
        let Some(file) = self.file_path().filter(|_| !self.file_state.is_remote()) else {
            return termide_core::CommandContext::default();
        };
        termide_core::CommandContext {
            file: Some(file.to_path_buf()),
            files: vec![file.to_path_buf()],
            line: Some(self.cursor.line + 1),
            col: Some(self.cursor.column + 1),
        }
    }
}

impl Editor {
    fn dispatch_key(&mut self, chord: termide_core::KeyChord) -> Vec<PanelEvent> {
        let key = chord.raw;

        // The syntax-language picker owns input while open.
        if let Some(picker) = self.syntax_picker.as_mut() {
            use crate::syntax_picker::PickerAction;
            match picker.handle_key(key) {
                PickerAction::Select(lang) => self.apply_syntax(&lang),
                PickerAction::Cancel => self.syntax_picker = None,
                PickerAction::None => {}
            }
            return vec![PanelEvent::NeedsRedraw];
        }

        // Any keyboard input should make viewport follow cursor again
        self.scroll_follows_cursor = true;

        // Close hover popups on any key press
        // For Escape, just close the popup and don't process further if one was open
        let had_popup = self.lsp.hover_popup.is_some()
            || self.lsp.completion_popup.is_some()
            || self.lsp.code_action_popup.is_some();
        self.close_hover_popup();

        if had_popup && key.code == crossterm::event::KeyCode::Esc {
            // Close completion / code-action popups if open
            if self.lsp.completion_popup.is_some() {
                self.cancel_completion();
            }
            if self.lsp.code_action_popup.is_some() {
                self.cancel_code_action();
            }
            // Just close the popup, don't trigger other Escape actions
            return vec![];
        }

        // Note: Key translation should be done at app level before calling handle_key
        // If you need translation, call termide_keyboard::KeyNormalizer::canonicalize

        // The viewer's hex/text toggle (configurable, default Ctrl+L) swaps this
        // editor in place for the hex viewer of the same file — the inverse of
        // the binary viewer's toggle. Blocked when the buffer has unsaved edits
        // so the swap can't discard them.
        if self.hotkeys.matches("viewer_toggle_hex", &key) {
            if let Some(path) = self.file_path().map(|p| p.to_path_buf()) {
                if self.buffer_is_modified() {
                    return vec![PanelEvent::ShowMessage(
                        t().editor_save_before_hex().to_string(),
                    )];
                }
                return vec![PanelEvent::SwapActiveToHex(path)];
            }
            return vec![];
        }

        // Toggle view (read-only) ↔ edit. For Markdown the same key swaps to the
        // rendered preview instead (source ↔ preview is the view/edit axis).
        if self.hotkeys.matches("viewer_toggle_view", &key) {
            if let Some(ev) = self.preview_swap_event() {
                if self.buffer_is_modified() {
                    return vec![PanelEvent::ShowMessage(
                        t().editor_save_before_preview().to_string(),
                    )];
                }
                return vec![ev];
            }
            return self.toggle_edit_events();
        }

        // The inline find/replace bar (before vim / command processing). Tab
        // toggles focus between the bar and the buffer "results" zone, like the
        // file manager. In the bar zone the bar owns keys; in the buffer zone
        // keys fall through to normal editor handling (cursor navigation, F3
        // stepping), with Esc closing the bar.
        if self.find_bar.is_some() {
            use crossterm::event::KeyCode;
            let plain = key.modifiers.is_empty();
            if plain && key.code == KeyCode::Tab {
                self.find_bar_focus_buffer = !self.find_bar_focus_buffer;
                return vec![PanelEvent::NeedsRedraw];
            }
            if self.find_bar_focus_buffer {
                if plain && key.code == KeyCode::Esc {
                    self.close_find_bar();
                    return vec![PanelEvent::NeedsRedraw];
                }
                // else fall through to normal buffer handling below
            } else {
                return self.handle_find_bar_key(key);
            }
        }

        // Breakpoints and the debug launch leave the text alone, so they work
        // in view mode and in every Vim mode too.
        if self.hotkeys.matches("toggle_breakpoint", &key) {
            if self.file_path().is_some() {
                self.toggle_breakpoint();
                return vec![PanelEvent::NeedsRedraw];
            }
            return vec![];
        }
        if self.hotkeys.matches("start_debug", &key) {
            let file = self.file_path().map(|p| p.to_path_buf());
            return vec![PanelEvent::StartDebug { file }];
        }
        // So do stepping through the git changes and moving them in and out
        // of the index; a revert edits the text, so view mode refuses it.
        if self.hotkeys.matches("next_change", &key) {
            return self.goto_change(true);
        }
        if self.hotkeys.matches("prev_change", &key) {
            return self.goto_change(false);
        }
        if self.hotkeys.matches("stage_change", &key) {
            return self.stage_change();
        }
        if self.hotkeys.matches("unstage_change", &key) {
            return self.unstage_change();
        }
        if self.hotkeys.matches("revert_change", &key) {
            return self.revert_change();
        }
        if self.hotkeys.matches("send_to_agent", &key) {
            return self.send_to_agent();
        }
        // Folding hides text without changing it: view mode and every Vim
        // mode have it too.
        if self.hotkeys.matches("fold", &key) {
            self.fold();
            return vec![PanelEvent::NeedsRedraw];
        }
        if self.hotkeys.matches("unfold", &key) {
            self.unfold();
            return vec![PanelEvent::NeedsRedraw];
        }
        if self.hotkeys.matches("fold_all", &key) {
            self.fold_all();
            return vec![PanelEvent::NeedsRedraw];
        }
        if self.hotkeys.matches("unfold_all", &key) {
            self.unfold_all();
            return vec![PanelEvent::NeedsRedraw];
        }

        // Collect events from internal state
        let mut events = Vec::new();

        // Handle Vim mode if enabled
        if let Some(ref mut vim_state) = self.vim {
            use crate::vim::{handle_vim_key, VimKeyResult};

            let result = handle_vim_key(vim_state, key);

            match result {
                VimKeyResult::Consumed => return events,
                VimKeyResult::PassThrough => {
                    // In insert mode, fall through to normal editor handling
                }
                VimKeyResult::Unhandled => {
                    // Key not recognized by vim in NORMAL/VISUAL mode - ignore it
                    return events;
                }
                _ => {
                    // Execute vim action
                    if let Some(panel_events) = self.execute_vim_result(result) {
                        events.extend(panel_events);
                    }
                    // Convert status_message to event
                    if let Some(message) = self.status_message.take() {
                        events.push(PanelEvent::SetStatusMessage {
                            message,
                            is_error: false,
                        });
                    }
                    return events;
                }
            }
        }

        let command = keyboard::EditorCommand::from_key_event(
            key,
            self.config.read_only,
            self.search.state.is_some(),
            self.selection.is_some(),
            self.lsp.completion_popup.is_some(),
            self.lsp.code_action_popup.is_some(),
            &self.hotkeys,
        );

        // Execute command and handle errors
        if let Err(e) = command.execute(self) {
            events.push(PanelEvent::SetStatusMessage {
                message: e.to_string(),
                is_error: true,
            });
        }

        // Convert status_message to event and take it (removes from legacy field)
        if let Some(message) = self.status_message.take() {
            events.push(PanelEvent::SetStatusMessage {
                message,
                is_error: false,
            });
        }

        events
    }

    fn dispatch_mouse(
        &mut self,
        mouse: crossterm::event::MouseEvent,
        panel_area: Rect,
    ) -> Vec<PanelEvent> {
        // The language picker owns the mouse while open (scroll / click / click-away).
        if let Some(picker) = self.syntax_picker.as_mut() {
            use crate::syntax_picker::PickerAction;
            match picker.handle_mouse(mouse) {
                PickerAction::Select(lang) => self.apply_syntax(&lang),
                PickerAction::Cancel => self.syntax_picker = None,
                PickerAction::None => {}
            }
            return vec![PanelEvent::NeedsRedraw];
        }
        if self
            .find_bar
            .as_ref()
            .is_some_and(|bar| bar.mouse_hits(mouse))
        {
            return self.handle_find_bar_mouse(mouse);
        }
        self.handle_mouse_event(mouse, panel_area)
    }
}

#[cfg(test)]
mod hover_key_tests {
    //! Issue #63: `show_hover` (Ctrl+K) asked the server and built the popup,
    //! but the popup was only drawn at the mouse pointer, so a keyboard-only
    //! user never saw it.
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use termide_core::{KeyChord, Panel};

    fn config() -> Config {
        let mut c = Config::default();
        c.normalize();
        c
    }

    fn editor(vim: bool) -> Editor {
        let mut e = Editor::with_config(crate::config::EditorConfig {
            vim_mode: vim,
            ..Default::default()
        });
        e.hotkeys = build_editor_hotkey_table(&config());
        e
    }

    fn ctrl_k() -> KeyChord {
        KeyChord::identity(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL))
    }

    /// A hover the way gopls answers it: a Markdown signature and doc.
    fn gopls_hover() -> lsp_types::Hover {
        lsp_types::Hover {
            contents: lsp_types::HoverContents::Markup(lsp_types::MarkupContent {
                kind: lsp_types::MarkupKind::Markdown,
                value: "```go\nfunc println(args ...Type)\n```\n\n---\n\n\
                        The println built-in function formats its arguments."
                    .into(),
            }),
            range: None,
        }
    }

    /// Escape drops a half-typed Vim command in the editor instead of
    /// reaching the app, which would offer to close the panel.
    #[test]
    fn escape_after_a_half_typed_vim_command_stays_in_the_editor() {
        let mut e = editor(true);
        assert!(!e.captures_escape(), "nothing pending: Escape is the app's");
        let key = |c| KeyChord::identity(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        for typed in [&['d'][..], &['g'], &['2'], &['z']] {
            for &c in typed {
                e.handle_key(key(c));
            }
            assert!(e.captures_escape(), "after {typed:?}");
            e.handle_key(KeyChord::identity(KeyEvent::new(
                KeyCode::Esc,
                KeyModifiers::NONE,
            )));
            assert!(!e.captures_escape(), "Escape dropped {typed:?}");
        }
    }

    #[test]
    fn ctrl_k_requests_hover() {
        let mut e = editor(false);
        e.handle_key(ctrl_k());
        assert!(e.lsp.pending_hover_request.is_some());
    }

    #[test]
    fn ctrl_k_requests_hover_in_vim_normal_mode() {
        let mut e = editor(true);
        e.handle_key(ctrl_k());
        assert!(e.lsp.pending_hover_request.is_some());
    }

    #[test]
    fn keyboard_hover_is_drawn_without_a_mouse_position() {
        let mut e = editor(false);
        e.buffer = termide_buffer::TextBuffer::from_text(
            "package main\n\nfunc main() {\n\tprintln(1)\n}\n",
        );
        e.handle_key(ctrl_k());
        // The server's answer, as `poll_hover` would install it.
        e.lsp.hover_popup = crate::hover_popup::HoverPopup::from_hover(gopls_hover());
        assert!(e.lsp.hover_popup.is_some());
        assert!(e.lsp.last_mouse_position.is_none());

        let area = Rect::new(0, 0, 100, 30);
        let mut buf = Buffer::empty(area);
        e.render_content(area, &mut buf, &Theme::default(), &config(), true, None);
        assert!(
            e.lsp.hover_popup_rect.is_some(),
            "hover popup was not drawn"
        );
    }
}
