//! Settings modal state model: construction, sizing, sidebar/content-row
//! navigation, scroll clamping, and inline-edit commit logic.

use ratatui::layout::Rect;
use termide_config::Config;
use termide_i18n as i18n;

use super::connection;
use super::fields::{fields_for_tab, get_field_value, ContentRow, FieldType};
use super::kb::{kb_binding_names, kb_keys_of, KB_SECTIONS};
use super::{
    Confirm, FocusArea, KbCapture, KbMode, SettingsModal, SettingsSave, SettingsTab, SidebarRow,
    BUTTON_CLOSE, BUTTON_RESET, BUTTON_STORAGE, TOP_LEVEL_TABS,
};

impl SettingsModal {
    /// Whether keys go into a field, a dropdown or a binding being captured,
    /// rather than to the window.
    pub fn takes_every_key(&self) -> bool {
        self.editing || self.enum_picker.is_some() || matches!(self.kb_mode, KbMode::Capturing(_))
    }

    /// Build the modal over the effective `config`. `global_layer` is
    /// defaults + global file; `in_project` tells whether
    /// `<project>/.termide/config.toml` exists, i.e. where changes are
    /// stored. The modal never touches the filesystem: it hands each change
    /// to the app through [`SettingsModal::take_save_request`].
    pub fn new(config: Config, global_layer: Config, in_project: bool) -> Self {
        let lsp_server_keys = Self::sorted_server_keys(&config);
        let mut m = Self {
            config,
            global_layer,
            active_tab: SettingsTab::General,
            sidebar_cursor: 0,
            sidebar_scroll: 0,
            // Expanded from the start: the group holds nine sections, and
            // leaving it collapsed hides every keybinding behind a step users
            // have no reason to expect.
            keybindings_expanded: true,
            focus: FocusArea::Sidebar,
            field_cursor: 0,
            content_scroll: 0,
            content_visible: 0,
            editing: false,
            edit_input: termide_ui::TextInput::new(),
            edit_area: None,
            field_drag: false,
            clicks: termide_ui::ClickTracker::new(),
            reset_available: false,
            enum_picker: None,
            lsp_server_keys,
            page: None,
            debugger_defaults: Default::default(),
            command_hotkeys: Vec::new(),
            plugin_names: Vec::new(),
            builtin_plugins: Default::default(),
            model_fetch_request: None,
            stored_api_keys: Default::default(),
            api_key_changes: Vec::new(),
            kb_mode: KbMode::Bindings,
            kb_section: 0,
            kb_cursor: 0,
            kb_key_cursor: 0,
            kb_scroll: 0,
            kb_visible: 0,
            kb_rows: Vec::new(),
            kb_clicks: termide_ui::ClickTracker::new(),
            kb_capture_message: None,
            selected_button: BUTTON_STORAGE,
            in_project,
            save_pending: false,
            confirm: None,
            model_options: Vec::new(),
            model_options_owner: None,
            models_loading: false,
            reasoning_options: Vec::new(),
            reasoning_check: false,
            last_modal_area: None,
            last_sidebar_area: None,
            last_content_area: None,
            last_buttons_area: None,
        };
        m.field_cursor = m.first_selectable_row();
        m.refresh_reset_available();
        m
    }

    /// Provide the model list for the connection requested by the app, so the
    /// model field's dropdown lists them; an empty list ends the wait with
    /// none (the endpoint or agent could not list them). Each model is its id
    /// and the name to show for it, the id itself when the provider gives none.
    pub fn set_model_options(&mut self, models: Vec<(String, String)>) {
        self.model_options = models;
        self.models_loading = false;
    }

    /// Provide the reasoning levels the open connection's CLI agent offers
    /// for its model, fetched with the models; push them before
    /// [`Self::set_model_options`], which ends the wait. After a change of
    /// model, a stored level the new one does not offer is cleared; an
    /// empty list (none offered, or the agent could not be asked) clears
    /// nothing.
    pub fn set_reasoning_options(&mut self, mut levels: Vec<(String, String)>) {
        // A side model field can fetch another connection's CLI agent. Its
        // levels must not replace the open connection's reasoning choices.
        if self
            .open_connection_name()
            .is_none_or(|name| self.model_options_owner.as_deref() != Some(name))
        {
            return;
        }
        // An agent's own "default" entry is what the empty value already
        // stands for (Claude Code lists one).
        levels.retain(|(id, _)| id != "default");
        let check = std::mem::take(&mut self.reasoning_check);
        if check && !levels.is_empty() {
            let name = self.open_connection_name().map(str::to_string);
            let connection = name.and_then(|name| self.config.ai.connections.get_mut(&name));
            if let Some(connection) = connection {
                if !connection.reasoning.is_empty()
                    && !levels.iter().any(|(id, _)| *id == connection.reasoning)
                {
                    connection.reasoning.clear();
                    self.mark_dirty();
                }
            }
        }
        self.reasoning_options = levels;
    }

    /// The dropdown options for a field of the tab the content shows.
    pub(super) fn enum_options_for(
        &self,
        field_index: usize,
    ) -> Option<crate::settings::fields::EnumOptions> {
        match self.field_tab() {
            SettingsTab::Connection => self.connection_enum_options(field_index),
            tab => crate::settings::fields::enum_options(&self.config, tab, field_index),
        }
    }

    /// A field's value, as its row shows it, in the tab the content shows.
    pub(super) fn field_value(&self, index: usize) -> String {
        self.page_value(index)
            .unwrap_or_else(|| get_field_value(&self.config, self.field_tab(), index))
    }

    fn sorted_server_keys(config: &Config) -> Vec<String> {
        let mut keys: Vec<String> = config.lsp.servers.keys().cloned().collect();
        keys.sort();
        keys
    }

    pub(super) fn refresh_server_keys(&mut self) {
        self.lsp_server_keys = Self::sorted_server_keys(&self.config);
    }

    // ---- Sizing ----

    pub(super) fn calculate_size(screen: Rect) -> Rect {
        let w = ((screen.width as usize * 90) / 100).clamp(80, 140);
        let h = ((screen.height as usize * 85) / 100).clamp(20, 50);
        // The screen bounds it last: a modal wider than a narrow terminal
        // would be drawn outside the buffer.
        let w = w.max(60).min(screen.width as usize);
        let h = h.max(16).min(screen.height as usize);
        let x = (screen.width as usize).saturating_sub(w) / 2;
        let y = (screen.height as usize).saturating_sub(h) / 2;
        Rect::new(x as u16, y as u16, w as u16, h as u16)
    }

    // ---- Sidebar helpers ----

    /// Build the visible sidebar rows (respects `keybindings_expanded`).
    pub(super) fn visible_sidebar_rows(&self) -> Vec<SidebarRow> {
        let mut rows: Vec<SidebarRow> = TOP_LEVEL_TABS
            .iter()
            .map(|&t| SidebarRow::Leaf(t))
            .collect();
        rows.push(SidebarRow::KbGroupHeader);
        if self.keybindings_expanded {
            for i in 0..KB_SECTIONS.len() {
                rows.push(SidebarRow::KbChild(i));
            }
        }
        rows
    }

    /// Find the sidebar cursor index matching the current `active_tab` / `kb_section`.
    pub(super) fn sidebar_cursor_for_active(&self) -> usize {
        let rows = self.visible_sidebar_rows();
        for (i, row) in rows.iter().enumerate() {
            match *row {
                SidebarRow::Leaf(tab) if tab == self.active_tab => return i,
                SidebarRow::KbChild(idx)
                    if self.active_tab == SettingsTab::Keybindings && idx == self.kb_section =>
                {
                    return i;
                }
                SidebarRow::KbGroupHeader
                    if self.active_tab == SettingsTab::Keybindings
                        && !self.keybindings_expanded =>
                {
                    return i;
                }
                _ => {}
            }
        }
        0
    }

    /// Update `active_tab` etc to match the row under the cursor, WITHOUT toggling group
    /// expansion (used by arrow/tab navigation).
    pub(super) fn preview_sidebar_row(&mut self, row: SidebarRow) {
        match row {
            SidebarRow::Leaf(tab) => {
                self.active_tab = tab;
                self.page = None;
                self.content_scroll = 0;
                self.editing = false;
                self.field_cursor = self.first_selectable_row();
            }
            SidebarRow::KbGroupHeader => {
                // No-op on navigation: keep whatever was active.
            }
            SidebarRow::KbChild(idx) => {
                self.active_tab = SettingsTab::Keybindings;
                self.kb_section = idx;
                self.reset_kb_cursors();
                self.editing = false;
            }
        }
    }

    /// Put every Keybindings-tab cursor back at the start, and drop the click
    /// spans the last frame recorded: they belong to the section they were
    /// drawn for, and a click must not be resolved against another one.
    pub(super) fn reset_kb_cursors(&mut self) {
        self.kb_mode = KbMode::Bindings;
        self.kb_cursor = 0;
        self.kb_key_cursor = 0;
        self.kb_scroll = 0;
        self.kb_rows.clear();
        self.kb_capture_message = None;
    }

    /// Activate a row explicitly (Enter / mouse click). Toggles group header,
    /// otherwise behaves like `preview_sidebar_row`.
    pub(super) fn activate_sidebar_row(&mut self, row: SidebarRow) {
        match row {
            SidebarRow::KbGroupHeader => {
                self.keybindings_expanded = !self.keybindings_expanded;
                if self.keybindings_expanded {
                    self.active_tab = SettingsTab::Keybindings;
                    self.reset_kb_cursors();
                }
            }
            other => self.preview_sidebar_row(other),
        }
    }

    /// Act on a click inside the Keybindings list.
    ///
    /// `row` is the binding row and `column` the screen column, both resolved
    /// by the caller. A click on a key of the row selects that key, so the
    /// next `Enter` or `Delete` acts on what was clicked rather than on the
    /// first alternative. A click on the `+` slot starts capturing straight
    /// away: the slot is one column wide and drawn only on the focused row, so
    /// hitting it is deliberate. A second click on the same key within the
    /// double-click interval captures it, the way a double click edits a text
    /// field elsewhere in the modal.
    pub(super) fn kb_click(&mut self, row: usize, column: u16) {
        let names = kb_binding_names(self.kb_section);
        if row >= names.len() {
            return;
        }
        self.kb_cursor = row;
        self.kb_capture_message = None;

        // Resolve the click against the slots this row was drawn with, so a
        // row whose keys were cut off by the width cannot be hit on a column
        // that showed something else. The `+` is in the slots of the focused
        // row only, so a click at its column on another row is not an add.
        let hit = self
            .kb_rows
            .iter()
            .find(|(i, _)| *i == row)
            .and_then(|(_, slots)| {
                slots
                    .iter()
                    .find(|s| s.span.0 <= column && column < s.span.1)
            })
            .map(|slot| (slot.key, slot.span.0));

        // A double click is two clicks on the *same* slot: keying the tracker
        // by the slot's start column keeps two quick clicks on different keys
        // of one row from reading as a double click on either.
        let slot_id = (row as u16, hit.map(|(_, start)| start).unwrap_or(column));
        let double = self.kb_clicks.click(slot_id) >= 2;

        match hit {
            // The `+` slot: add another alternative.
            Some((None, _)) => {
                let keys = kb_keys_of(&self.config, self.kb_section, names[row]);
                self.kb_key_cursor = keys.len();
                self.kb_mode = KbMode::Capturing(KbCapture::Append);
            }
            Some((Some(key), _)) => {
                self.kb_key_cursor = key;
                if double {
                    self.kb_mode = KbMode::Capturing(KbCapture::Replace(key));
                }
            }
            // Empty part of the row: select the first key, ready for arrows.
            None => self.kb_key_cursor = 0,
        }
    }

    /// What Reset goes back to where the settings are stored: the global
    /// settings for a project, the shipped defaults for the global file.
    fn reset_target(&self) -> Config {
        if self.in_project {
            self.global_layer.clone()
        } else {
            // `Config::default()` derives its keybindings, so they are all
            // unset there; without normalising, the Keybindings tab would
            // show an empty list until the modal is reopened.
            let mut defaults = Config::default();
            defaults.normalize();
            defaults
        }
    }

    /// Recompute whether Reset has anything to reset.
    pub(super) fn refresh_reset_available(&mut self) {
        self.reset_available = if self.in_project {
            self.config.differs_from(&self.global_layer)
        } else {
            self.config.differs_from_defaults()
        };
    }

    /// Record a config change: it is saved at once, through
    /// [`SettingsModal::take_save_request`].
    pub(super) fn mark_dirty(&mut self) {
        self.save_pending = true;
        if !self.in_project {
            // The global file now holds this config, and a project created
            // later diffs against it.
            self.global_layer = self.config.clone();
        }
        self.refresh_reset_available();
    }

    /// The change to persist, if the config changed since the last call.
    /// The app polls this after every event and saves what it gets.
    pub fn take_save_request(&mut self) -> Option<SettingsSave> {
        if !std::mem::take(&mut self.save_pending) {
            return None;
        }
        Some(SettingsSave {
            config: self.config.clone(),
            in_project: self.in_project,
        })
    }

    /// Whether the settings are stored in the project rather than globally.
    pub fn stores_in_project(&self) -> bool {
        self.in_project
    }

    /// Replace the whole config (after a reset or a storage switch): drop
    /// whatever form was open on the old one and save the new one.
    fn replace_config(&mut self, config: Config) {
        self.config = config;
        self.refresh_server_keys();
        // The connection the page had open may be gone with the rest.
        self.page = None;
        self.enum_picker = None;
        self.kb_mode = KbMode::Bindings;
        self.field_cursor = self.first_selectable_row();
        self.content_scroll = 0;
        self.editing = false;
        self.mark_dirty();
    }

    /// Labels of the bottom buttons: the normal row, or the answers to the
    /// question being asked.
    pub(super) fn button_labels(&self) -> Vec<String> {
        let t = i18n::t();
        match self.confirm {
            None => vec![
                if self.in_project {
                    t.settings_storage_project()
                } else {
                    t.settings_storage_global()
                }
                .to_string(),
                if self.in_project {
                    t.settings_btn_reset_to_global()
                } else {
                    t.settings_btn_reset()
                }
                .to_string(),
                t.settings_btn_close().to_string(),
            ],
            Some(Confirm::Reset) => vec![
                t.settings_btn_reset().to_string(),
                t.settings_btn_cancel().to_string(),
            ],
            Some(Confirm::LeaveProject) => vec![
                t.settings_btn_discard().to_string(),
                t.settings_btn_move_to_global().to_string(),
                t.settings_btn_cancel().to_string(),
            ],
        }
    }

    /// The question shown above the buttons while one is asked.
    pub(super) fn confirm_prompt(&self) -> Option<&'static str> {
        let t = i18n::t();
        Some(match self.confirm? {
            Confirm::Reset if self.in_project => t.settings_confirm_reset_project(),
            Confirm::Reset => t.settings_confirm_reset_global(),
            Confirm::LeaveProject => t.settings_confirm_leave_project(),
        })
    }

    /// Ask `confirm` in the button row, starting on Cancel: the safe answer
    /// is the one Enter gives without looking.
    fn ask(&mut self, confirm: Confirm) {
        self.confirm = Some(confirm);
        self.focus = FocusArea::Buttons;
        self.selected_button = self.button_labels().len() - 1;
    }

    /// Leave the question, back on the button that asked it.
    fn end_confirm(&mut self, button: usize) {
        self.confirm = None;
        self.selected_button = button;
    }

    /// Press the selected button. Returns `true` when the modal should close.
    pub(super) fn press_button(&mut self) -> bool {
        let button = self.selected_button;
        match self.confirm {
            None => match button {
                BUTTON_STORAGE if self.in_project => self.ask(Confirm::LeaveProject),
                BUTTON_STORAGE => {
                    // The project file starts as an empty diff: nothing
                    // changes but where the next change goes.
                    self.in_project = true;
                    self.mark_dirty();
                }
                // Greyed out means inert.
                BUTTON_RESET if self.reset_available => self.ask(Confirm::Reset),
                BUTTON_CLOSE => return true,
                _ => {}
            },
            Some(Confirm::Reset) => {
                if button == super::RESET_CONFIRM {
                    let target = self.reset_target();
                    self.replace_config(target);
                }
                self.end_confirm(BUTTON_RESET);
            }
            Some(Confirm::LeaveProject) => {
                match button {
                    super::LEAVE_DISCARD => {
                        self.in_project = false;
                        let global = self.global_layer.clone();
                        self.replace_config(global);
                    }
                    super::LEAVE_MOVE => {
                        self.in_project = false;
                        // `mark_dirty` makes this config the global layer.
                        self.mark_dirty();
                    }
                    _ => {}
                }
                self.end_confirm(BUTTON_STORAGE);
            }
        }
        false
    }

    /// Esc in the button row: drop the question, or close the modal.
    /// Returns `true` when the modal should close.
    pub(super) fn escape_buttons(&mut self) -> bool {
        match self.confirm {
            Some(Confirm::Reset) => self.end_confirm(BUTTON_RESET),
            Some(Confirm::LeaveProject) => self.end_confirm(BUTTON_STORAGE),
            None => return true,
        }
        false
    }

    /// Whether a question is being asked in the button row.
    pub(super) fn confirming(&self) -> bool {
        self.confirm.is_some()
    }

    /// Clamp sidebar scroll so `sidebar_cursor` is visible.
    pub(super) fn clamp_sidebar_scroll(&mut self, visible: usize) {
        if self.sidebar_cursor < self.sidebar_scroll {
            self.sidebar_scroll = self.sidebar_cursor;
        }
        if visible > 0 && self.sidebar_cursor >= self.sidebar_scroll + visible {
            self.sidebar_scroll = self.sidebar_cursor - visible + 1;
        }
    }

    /// Localized label for the Keybindings group header (same as the tab label).
    pub(super) fn kb_group_label() -> String {
        i18n::t().settings_tab_keybindings().to_string()
    }

    /// Localized label for a Keybindings subsection (index into `KB_SECTIONS`).
    /// `KB_SECTIONS` itself stays the stable identifier the config uses; this
    /// is only for display.
    pub(super) fn kb_section_label(section: usize) -> String {
        let t = i18n::t();
        match section {
            0 => t.settings_kb_global(),
            1 => t.settings_kb_editor(),
            2 => t.settings_kb_file_manager(),
            3 => t.settings_kb_git_status(),
            4 => t.settings_kb_git_diff(),
            5 => t.settings_kb_git_log(),
            6 => t.settings_kb_terminal(),
            7 => t.settings_kb_database(),
            8 => t.settings_kb_viewer(),
            _ => "",
        }
        .to_string()
    }

    // ---- Content-row helpers ----

    /// Build the list of rows rendered in the content area for the active tab.
    /// Field indices reference `fields_for_tab(self.active_tab)`.
    pub(super) fn content_rows(&self) -> Vec<ContentRow> {
        use ContentRow::*;
        let t = i18n::t();
        match self.field_tab() {
            SettingsTab::General => vec![
                Header(t.settings_header_appearance()),
                Field(1),  // theme
                Field(2),  // language
                Field(3),  // icon_mode
                Field(11), // git_log.unicode_graph
                Spacer,
                Header(t.settings_header_input()),
                Field(0),  // vim_mode
                Field(10), // report_all_keys
                Spacer,
                Header(t.settings_header_layout()),
                Field(4), // auto_stack_threshold
                Field(5), // min_panel_width
                Spacer,
                Header(t.settings_header_notifications()),
                Field(6), // bell
                Spacer,
                Header(t.settings_header_performance()),
                Field(7), // resource_monitor_interval
                Spacer,
                Header(t.settings_header_instance()),
                Field(8), // always_detachable
                Field(9), // restore_projects
                Spacer,
                Header(t.settings_header_menu_bar()),
                Field(12), // menu.items: bookmarks
                Field(13), // commands
                Field(14), // windows
                Field(15), // ai
                Spacer,
                Header(t.settings_header_indicators()),
                Field(16), // menu.indicators: net
                Field(17), // battery
                Field(18), // ram
                Field(19), // cpu
                Field(20), // clock
            ],
            SettingsTab::Editor => vec![
                Header(t.settings_header_typing()),
                Field(0), // tab_size
                Field(2), // auto_indent
                Field(3), // auto_close_brackets
                Spacer,
                Header(t.settings_header_display()),
                Field(1), // word_wrap
                Field(4), // show_git_diff
                Field(5), // show_blame
                Spacer,
                Header(t.settings_header_performance()),
                Field(6), // large_file_threshold
            ],
            SettingsTab::FileManager => vec![
                Header(t.settings_header_display()),
                Field(0), // extended_view_width
                Field(2), // dir_size_in_wide_view
                Field(3), // dir_size_budget_ms
                Spacer,
                Header(t.settings_header_search()),
                Field(1), // content_search_max_file_size_mb
            ],
            SettingsTab::Terminal => vec![
                Field(0), // default_shell
                Field(1), // scrollback_lines
                Field(2), // shell_integration
            ],
            SettingsTab::Lsp => {
                let mut rows = vec![
                    Header(t.settings_header_general()),
                    Field(0), // enabled
                    Field(1), // auto_completion
                    Spacer,
                    Header(t.settings_header_timing()),
                    Field(2), // completion_delay
                    Field(3), // hover_delay
                    Spacer,
                    Header(t.settings_header_servers()),
                    LspAddServer,
                ];
                for i in 0..self.lsp_server_keys.len() {
                    rows.push(LspServer(i));
                }
                rows
            }
            SettingsTab::Logging => vec![Field(0), Field(1)],
            SettingsTab::Vfs => vec![Field(0), Field(1)],
            SettingsTab::Ai => {
                let mut rows = self.connection_list_rows();
                rows.extend([
                    Spacer,
                    Header(t.settings_header_model()),
                    Field(0),  // max_tokens
                    Field(1),  // reasoning
                    Field(10), // on a limit or an outage
                    Field(11), // where delegated tasks run
                    Field(12), // their model
                    Field(13), // the /goal judge
                    Field(14), // its model
                    Field(15), // the /handoff brief
                    Field(16), // its model
                    Spacer,
                    Header(t.settings_header_permissions()),
                    Field(7),  // permission mode for new sessions
                    Field(8),  // auto mode reviewer
                    Field(9),  // its model
                    Field(17), // messages between agents without the user
                    Field(19), // terminal sessions an agent session keeps open
                    Spacer,
                    Header(t.settings_header_notifications()),
                    Field(18), // the bell when a panel waits for the user
                    Spacer,
                    Header(t.settings_header_transcript()),
                    Field(2), // autofold
                    Spacer,
                    Header(t.settings_header_web()),
                    Field(3), // web backend
                    Field(4), // search engine
                    Field(5), // browser display
                    Field(6), // browser executable
                ]);
                rows
            }
            SettingsTab::Connection | SettingsTab::LspServer | SettingsTab::DebuggerPage => {
                self.page_rows()
            }
            SettingsTab::Debug => self.debug_tab_rows(),
            SettingsTab::Plugins => self.plugins_tab_rows(),
            SettingsTab::Keybindings => Vec::new(),
        }
    }

    pub(super) fn current_row(&self) -> Option<ContentRow> {
        self.content_rows().get(self.field_cursor).copied()
    }

    pub(super) fn current_field_idx(&self) -> Option<usize> {
        match self.current_row()? {
            ContentRow::Field(i) => Some(i),
            _ => None,
        }
    }

    pub(super) fn first_selectable_row(&self) -> usize {
        self.content_rows()
            .iter()
            .position(|r| r.is_selectable())
            .unwrap_or(0)
    }

    pub(super) fn last_selectable_row(&self) -> usize {
        let rows = self.content_rows();
        rows.iter()
            .enumerate()
            .rev()
            .find_map(|(i, r)| if r.is_selectable() { Some(i) } else { None })
            .unwrap_or(0)
    }

    /// Move cursor to the next selectable row in the given direction.
    /// Returns false if no further selectable row exists.
    pub(super) fn step_cursor(&mut self, forward: bool) -> bool {
        let rows = self.content_rows();
        if rows.is_empty() {
            return false;
        }
        let mut c = self.field_cursor.min(rows.len().saturating_sub(1));
        loop {
            if forward {
                if c + 1 >= rows.len() {
                    return false;
                }
                c += 1;
            } else if c == 0 {
                return false;
            } else {
                c -= 1;
            }
            if rows[c].is_selectable() {
                self.field_cursor = c;
                return true;
            }
        }
    }

    // ---- Scroll ----

    /// Mouse-wheel step over the content area: scroll the view by a few rows
    /// and pull the content cursor into it, so the render clamp keeps the new
    /// offset. Moving the cursor instead left the view still until the cursor
    /// reached its edge, which looked like lag — the more so with the content
    /// unfocused and the cursor not drawn. Focus is
    /// left alone; an inline edit and a key capture keep their
    /// cursor where it is.
    pub(super) fn wheel_content(&mut self, forward: bool) {
        const WHEEL_STEP: usize = 3;
        if self.editing {
            return;
        }
        if self.active_tab == SettingsTab::Keybindings {
            if self.kb_mode != KbMode::Bindings {
                return;
            }
            // The wheel scrolls the window, not the cursor: moving the cursor
            // left the view still until it reached the edge, which looked
            // like lag, all the more so with the content unfocused and the
            // cursor not drawn. The cursor is pulled into the new window.
            let len = kb_binding_names(self.kb_section).len();
            let visible = self.kb_visible.max(1);
            let max_scroll = len.saturating_sub(visible);
            self.kb_scroll = if forward {
                (self.kb_scroll + WHEEL_STEP).min(max_scroll)
            } else {
                self.kb_scroll.saturating_sub(WHEEL_STEP)
            };
            let last = len.saturating_sub(1);
            let low = self.kb_scroll.min(last);
            let high = (self.kb_scroll + visible - 1).min(last);
            let cursor = self.kb_cursor.clamp(low, high);
            if cursor != self.kb_cursor {
                self.kb_cursor = cursor;
                self.kb_key_cursor = 0;
            }
            return;
        }
        let rows = self.content_rows();
        if rows.is_empty() {
            return;
        }
        let visible = self.content_visible.max(1);
        let max_scroll = rows.len().saturating_sub(visible);
        self.content_scroll = if forward {
            (self.content_scroll + WHEEL_STEP).min(max_scroll)
        } else {
            self.content_scroll.saturating_sub(WHEEL_STEP)
        };
        // Pull the cursor onto the nearest selectable row of the new window;
        // a window of headers only keeps it, and the render clamp wins.
        let low = self.content_scroll;
        let high = (low + visible).min(rows.len());
        let window = low..high;
        if !window.contains(&self.field_cursor) {
            let pick = if self.field_cursor < low {
                window.clone().find(|&i| rows[i].is_selectable())
            } else {
                window.clone().rev().find(|&i| rows[i].is_selectable())
            };
            if let Some(i) = pick {
                self.field_cursor = i;
            }
        }
    }

    pub(super) fn clamp_scroll(&mut self, visible: usize) {
        self.content_scroll =
            termide_ui::ensure_offset_visible(self.content_scroll, self.field_cursor, visible);
    }

    /// Commit the current edit buffer to the config.
    pub(super) fn commit_edit(&mut self) {
        let tab = self.field_tab();
        let Some(field_idx) = self.current_field_idx() else {
            self.editing = false;
            return;
        };
        // A typed API key goes to the vault, not the config, and is not
        // kept in the field.
        if self.is_api_key_field(field_idx) {
            let key = std::mem::take(&mut self.edit_input);
            self.store_api_key(key.text());
            self.editing = false;
            return;
        }
        let fields = fields_for_tab(tab);
        let Some(desc) = fields.get(field_idx) else {
            self.editing = false;
            return;
        };

        match desc.field_type {
            FieldType::Number => {
                // Empty or mistyped input keeps the value: a `0` in its place
                // would turn off the vault's auto-lock or time out every
                // remote connection at once.
                if let Ok(val) = self.edit_input.text().trim().parse::<u64>() {
                    self.apply_number(tab, field_idx, val);
                    self.mark_dirty();
                }
            }
            FieldType::OptionalText => {
                let text = self.edit_input.text().to_string();
                self.apply_text(tab, field_idx, &text);
                self.mark_dirty();
            }
            FieldType::OptionalNumber => {
                // Empty or zero clears the field back to "(auto)".
                let val = self
                    .edit_input
                    .text()
                    .trim()
                    .parse::<u64>()
                    .ok()
                    .filter(|n| *n > 0);
                self.apply_optional_number(tab, field_idx, val);
                self.mark_dirty();
            }
            // The model fields: enums, but their typed-id escape commits text.
            FieldType::Enum
                if tab == SettingsTab::Connection && connection::is_model_field(field_idx) =>
            {
                let text = self.edit_input.text().to_string();
                self.apply_connection_text(field_idx, &text);
                self.mark_dirty();
            }
            _ => {}
        }
        self.editing = false;
    }

    /// Cancel the current inline edit.
    pub(super) fn cancel_edit(&mut self) {
        if self
            .current_field_idx()
            .is_some_and(|i| self.is_api_key_field(i))
        {
            self.edit_input = termide_ui::TextInput::new();
        }
        self.editing = false;
    }

    /// Whether field `index` of the tab shown is one a project may not set
    /// while the settings are stored in the project: a program termide
    /// starts, a file it writes, where a key is sent, the agent's mode and
    /// who reviews its calls, or a limit the user set (agent messages, the vault's lock time). The
    /// config loader drops these from a project file, so editing one here
    /// would last only until the next load.
    pub(super) fn is_global_only(&self, index: usize) -> bool {
        use super::fields;
        if let Some(page) = self.shown_page() {
            return self.in_project && page.kind.is_global_only(index);
        }
        self.in_project
            && match self.active_tab {
                SettingsTab::Terminal | SettingsTab::Logging => index == 0,
                SettingsTab::Vfs => index == 1,
                SettingsTab::Ai => {
                    index == fields::AI_CHROME_PATH_FIELD
                        || index == fields::AI_PERMISSION_MODE_FIELD
                        || index == fields::AI_MAX_AGENT_MESSAGES_FIELD
                        || index == fields::AI_AUTO_REVIEWER_FIELD
                        || index == fields::AI_AUTO_REVIEWER_FIELD + 1
                }
                _ => false,
            }
    }

    /// Start editing the current field.
    pub(super) fn start_edit(&mut self) {
        let Some(field_idx) = self.current_field_idx() else {
            return;
        };
        if self.is_global_only(field_idx) {
            return;
        }
        let fields = fields_for_tab(self.field_tab());
        let Some(desc) = fields.get(field_idx) else {
            return;
        };
        // Model fields are enums, but their "type an id" escape edits inline.
        let is_model =
            self.field_tab() == SettingsTab::Connection && connection::is_model_field(field_idx);
        match desc.field_type {
            FieldType::Bool => return,
            FieldType::Enum if !is_model && !self.is_api_key_field(field_idx) => return,
            _ => {}
        }
        let value = if let Some(text) = self.page_edit_text(field_idx) {
            text
        } else if self.field_tab() == SettingsTab::Debug && field_idx == super::debugger::NATIVE {
            self.config.debug.native.join(", ")
        } else if let Some((side, true)) = (self.field_tab() == SettingsTab::Ai)
            .then(|| super::fields::side_field(&self.config, field_idx))
            .flatten()
        {
            // A side model's own id, not the placeholder an empty one shows.
            side.model.clone()
        } else {
            let mut value = self.field_value(field_idx);
            // Strip "(auto)" / "(none)" placeholders
            if value.starts_with('(') {
                value.clear();
            }
            value
        };
        self.edit_input = termide_ui::TextInput::with_text(value);
        self.editing = true;
    }

    fn apply_number(&mut self, tab: SettingsTab, index: usize, val: u64) {
        // A value past the field's type keeps its largest, never wraps.
        let u16_of = |val: u64| u16::try_from(val).unwrap_or(u16::MAX);
        let usize_of = |val: u64| usize::try_from(val).unwrap_or(usize::MAX);
        match tab {
            SettingsTab::General => match index {
                4 => self.config.general.auto_stack_threshold = u16_of(val),
                5 => self.config.general.min_panel_width = u16_of(val),
                7 => {
                    self.config.general.resource_monitor_interval =
                        val.max(termide_config::defaults::MIN_RESOURCE_MONITOR_INTERVAL)
                }
                _ => {}
            },
            SettingsTab::Editor => match index {
                0 => self.config.editor.tab_size = usize_of(val).max(1),
                6 => self.config.editor.large_file_threshold_mb = val,
                _ => {}
            },
            SettingsTab::FileManager => match index {
                0 => self.config.file_manager.extended_view_width = usize_of(val),
                1 => self.config.file_manager.content_search_max_file_size_mb = val,
                3 => self.config.file_manager.dir_size_budget_ms = val,
                _ => {}
            },
            SettingsTab::Terminal => {
                if index == 1 {
                    self.config.terminal.scrollback_lines = usize::try_from(val)
                        .unwrap_or(usize::MAX)
                        .min(termide_config::defaults::MAX_SCROLLBACK_LINES);
                }
            }
            SettingsTab::Lsp => match index {
                2 => self.config.lsp.completion_delay_ms = val,
                3 => self.config.lsp.hover_delay_ms = val,
                _ => {}
            },
            SettingsTab::Vfs => match index {
                0 => self.config.vfs.connection_timeout_secs = val.max(1),
                1 => self.config.vault.lock_after_mins = val,
                _ => {}
            },
            SettingsTab::Ai => match index {
                0 => self.config.ai.max_tokens_per_turn = i64::try_from(val).unwrap_or(i64::MAX),
                super::fields::AI_MAX_AGENT_MESSAGES_FIELD => {
                    self.config.ai.max_agent_messages = u32::try_from(val).unwrap_or(u32::MAX);
                }
                super::fields::AI_MAX_TERMINAL_SESSIONS_FIELD => {
                    // The agent keeps one at least, whatever the field says.
                    self.config.ai.max_terminal_sessions =
                        usize::try_from(val).unwrap_or(usize::MAX).max(1);
                }
                _ => {}
            },
            SettingsTab::Connection => self.apply_connection_number(index, val),
            _ => {}
        }
    }

    /// Apply an optional-number field (`None` means "(auto)").
    fn apply_optional_number(&mut self, tab: SettingsTab, index: usize, val: Option<u64>) {
        if tab == SettingsTab::Connection
            && matches!(
                index,
                connection::CONTEXT_WINDOW | connection::CONTEXT_LIMIT
            )
        {
            self.apply_connection_window(index, val);
        }
    }

    fn apply_text(&mut self, tab: SettingsTab, index: usize, text: &str) {
        match tab {
            SettingsTab::Terminal => {
                if index == 0 {
                    if text.is_empty() {
                        self.config.terminal.default_shell = None;
                    } else {
                        self.config.terminal.default_shell = Some(text.to_string());
                    }
                }
            }
            SettingsTab::Logging => {
                if index == 0 {
                    if text.is_empty() {
                        self.config.logging.file_path = None;
                    } else {
                        self.config.logging.file_path = Some(text.to_string());
                    }
                }
            }
            SettingsTab::Ai => {
                if index == super::fields::AI_CHROME_PATH_FIELD {
                    self.config.ai.web.chrome_path = text.to_string();
                } else if super::fields::side_field(&self.config, index)
                    .is_some_and(|(_, is_model)| is_model)
                {
                    if let Some(side) = super::fields::side_field_mut(&mut self.config, index) {
                        side.model = text.trim().to_string();
                    }
                }
            }
            SettingsTab::Connection | SettingsTab::LspServer | SettingsTab::DebuggerPage => {
                self.apply_page_text(index, text)
            }
            SettingsTab::Debug if index == super::debugger::NATIVE => self.apply_debug_native(text),
            _ => {}
        }
    }
}

#[cfg(test)]
mod content_row_tests {
    use super::*;
    use crate::settings::fields::fields_for_tab;

    /// On a terminal smaller than the modal's least size the modal takes
    /// the screen, not more: drawn past it, it panicked.
    #[test]
    fn the_modal_stays_on_a_small_screen() {
        let screen = Rect::new(0, 0, 48, 12);
        let modal = SettingsModal::calculate_size(screen);
        assert_eq!(modal, screen);
        let large = SettingsModal::calculate_size(Rect::new(0, 0, 200, 60));
        assert_eq!((large.width, large.height), (140, 50));
    }

    /// `content_rows` lists the fields to render by hand, one `Field(i)` per
    /// entry, while `fields_for_tab` declares what exists. Nothing connects
    /// them, so a setting added to the descriptor list but not to the rows is
    /// simply invisible in the modal — configurable only by editing the TOML.
    /// This test is what notices.
    #[test]
    fn every_declared_field_is_rendered_somewhere() {
        let tabs = [
            SettingsTab::General,
            SettingsTab::Editor,
            SettingsTab::FileManager,
            SettingsTab::Terminal,
            SettingsTab::Lsp,
            SettingsTab::Debug,
            SettingsTab::Logging,
            SettingsTab::Vfs,
            SettingsTab::Ai,
        ];

        for tab in tabs {
            let mut modal = SettingsModal::new(Config::default(), Config::default(), false);
            modal.active_tab = tab;

            let declared = fields_for_tab(tab).len();
            let rendered: Vec<usize> = modal
                .content_rows()
                .into_iter()
                .filter_map(|row| match row {
                    ContentRow::Field(i) => Some(i),
                    _ => None,
                })
                .collect();

            for index in 0..declared {
                assert!(
                    rendered.contains(&index),
                    "{tab:?}: field {index} is declared but never rendered"
                );
            }
        }
    }

    #[test]
    fn the_scrollback_field_edits_the_terminal_setting() {
        let mut modal = SettingsModal::new(Config::default(), Config::default(), false);
        modal.active_tab = SettingsTab::Terminal;
        modal.field_cursor = modal
            .content_rows()
            .iter()
            .position(|row| *row == ContentRow::Field(1))
            .expect("the scrollback field is shown");
        assert_eq!(modal.field_value(1), "10000");

        modal.start_edit();
        modal.edit_input = termide_ui::TextInput::with_text("2500".to_string());
        modal.commit_edit();
        assert_eq!(modal.config.terminal.scrollback_lines, 2500);
        assert_eq!(modal.config.terminal.default_shell, None);

        modal.start_edit();
        modal.edit_input = termide_ui::TextInput::with_text("99999999999".to_string());
        modal.commit_edit();
        assert_eq!(modal.config.terminal.scrollback_lines, 1_000_000);
    }

    /// An emptied or mistyped number was saved as `0`: the vault's auto-lock
    /// went off and every remote connection timed out at once.
    #[test]
    fn a_number_field_left_empty_or_mistyped_keeps_its_value() {
        let mut modal = SettingsModal::new(Config::default(), Config::default(), false);
        modal.active_tab = SettingsTab::Vfs;
        for (field, text) in [(0, ""), (1, "15m"), (0, "0")] {
            modal.field_cursor = modal
                .content_rows()
                .iter()
                .position(|row| *row == ContentRow::Field(field))
                .expect("the field is shown");
            modal.start_edit();
            modal.edit_input = termide_ui::TextInput::with_text(text.to_string());
            modal.commit_edit();
        }
        assert_eq!(
            modal.config.vault.lock_after_mins,
            Config::default().vault.lock_after_mins
        );
        // A typed `0` is a value, but no timeout is shorter than a second.
        assert_eq!(modal.config.vfs.connection_timeout_secs, 1);

        modal.active_tab = SettingsTab::General;
        modal.apply_number(SettingsTab::General, 5, 65_536);
        assert_eq!(modal.config.general.min_panel_width, u16::MAX);
    }

    #[test]
    fn the_agent_messages_field_edits_the_limit_and_zero_lifts_it() {
        let field = super::super::fields::AI_MAX_AGENT_MESSAGES_FIELD;
        let mut modal = SettingsModal::new(Config::default(), Config::default(), false);
        modal.active_tab = SettingsTab::Ai;
        modal.field_cursor = modal
            .content_rows()
            .iter()
            .position(|row| *row == ContentRow::Field(field))
            .expect("the agent messages field is shown");
        assert_eq!(modal.field_value(field), "100");

        let set = |modal: &mut SettingsModal, text: &str| {
            modal.start_edit();
            modal.edit_input = termide_ui::TextInput::with_text(text.to_string());
            modal.commit_edit();
        };
        set(&mut modal, "40");
        assert_eq!(modal.config.ai.max_agent_messages, 40);
        set(&mut modal, "0");
        assert_eq!(modal.config.ai.max_agent_messages, 0);
        assert_eq!(
            modal.field_value(field),
            termide_i18n::t().settings_value_no_limit()
        );
    }

    #[test]
    fn the_terminal_sessions_field_edits_the_limit_and_keeps_one() {
        let field = super::super::fields::AI_MAX_TERMINAL_SESSIONS_FIELD;
        let mut modal = SettingsModal::new(Config::default(), Config::default(), false);
        modal.active_tab = SettingsTab::Ai;
        modal.field_cursor = modal
            .content_rows()
            .iter()
            .position(|row| *row == ContentRow::Field(field))
            .expect("the terminal sessions field is shown");
        assert_eq!(modal.field_value(field), "10");

        let set = |modal: &mut SettingsModal, text: &str| {
            modal.start_edit();
            modal.edit_input = termide_ui::TextInput::with_text(text.to_string());
            modal.commit_edit();
        };
        set(&mut modal, "4");
        assert_eq!(modal.config.ai.max_terminal_sessions, 4);
        set(&mut modal, "0");
        assert_eq!(modal.config.ai.max_terminal_sessions, 1);
        assert_eq!(
            modal.config.ai.max_agent_messages,
            Config::default().ai.max_agent_messages
        );
    }

    #[test]
    fn the_users_limits_are_global_only_in_a_project() {
        let field = super::super::fields::AI_MAX_AGENT_MESSAGES_FIELD;
        let mut modal = SettingsModal::new(Config::default(), Config::default(), false);
        modal.active_tab = SettingsTab::Ai;
        assert!(!modal.is_global_only(field));
        modal.in_project = true;
        assert!(modal.is_global_only(field));
        let reviewer = super::super::fields::AI_AUTO_REVIEWER_FIELD;
        assert!(modal.is_global_only(reviewer) && modal.is_global_only(reviewer + 1));
        let page = super::super::page::PageKind::Connection { auto_named: false };
        assert!(page.is_global_only(super::super::connection::REVIEWER));
        modal.active_tab = SettingsTab::Vfs;
        assert!(modal.is_global_only(1), "the vault's lock time");
        assert!(!modal.is_global_only(0), "the connection timeout");
    }
}

#[cfg(test)]
mod reset_availability_tests {
    use super::*;

    /// Reset used to grey out whenever the modal had no unsaved edits, which
    /// is the state it opens in — so a user who had configured termide and
    /// come back found the button dead exactly when it had the most to do.
    #[test]
    fn reset_is_offered_for_a_saved_non_default_config() {
        let mut config = Config::default();
        config.general.theme = "dracula".to_string();

        let mut modal = SettingsModal::new(config.clone(), config, false);
        assert!(modal.take_save_request().is_none(), "opening saves nothing");
        assert!(
            modal.reset_available,
            "but the config differs from the defaults, so reset has work to do"
        );
    }

    #[test]
    fn reset_is_inert_for_a_default_config() {
        let modal = SettingsModal::new(Config::default(), Config::default(), false);
        assert!(!modal.reset_available);
    }

    /// Editing a value makes reset available; resetting takes it away again.
    #[test]
    fn availability_follows_the_config() {
        let mut modal = SettingsModal::new(Config::default(), Config::default(), false);
        assert!(!modal.reset_available);

        modal.config.general.vim_mode = true;
        modal.mark_dirty();
        assert!(modal.reset_available);

        modal.config = Config::default();
        modal.mark_dirty();
        assert!(!modal.reset_available);
    }

    /// In a project, Reset goes back to the global settings, so a project
    /// that overrides nothing has nothing to reset even when the global
    /// settings are far from the defaults.
    #[test]
    fn in_a_project_reset_is_measured_against_the_global_settings() {
        let mut global = Config::default();
        global.general.vim_mode = true;
        let mut modal = SettingsModal::new(global.clone(), global, true);
        assert!(!modal.reset_available);

        modal.config.general.theme = "dracula".to_string();
        modal.mark_dirty();
        assert!(modal.reset_available);
    }
}

#[cfg(test)]
mod storage_tests {
    use super::*;
    use crate::settings::kb::{get_kb_value, kb_binding_names};
    use crate::settings::{LEAVE_DISCARD, LEAVE_MOVE, RESET_CONFIRM};

    fn press(modal: &mut SettingsModal, button: usize) -> bool {
        modal.selected_button = button;
        modal.press_button()
    }

    fn global_with_vim() -> Config {
        let mut global = Config::default();
        global.normalize();
        global.general.vim_mode = true;
        global
    }

    /// Every change is handed to the app once, with where it goes.
    #[test]
    fn a_change_is_saved_once() {
        let mut modal = SettingsModal::new(Config::default(), Config::default(), false);
        modal.config.general.vim_mode = true;
        modal.mark_dirty();

        let save = modal.take_save_request().expect("a change to save");
        assert!(save.config.general.vim_mode);
        assert!(!save.in_project);
        assert!(modal.take_save_request().is_none());
    }

    #[test]
    fn switching_to_the_project_keeps_the_settings_and_stores_them_there() {
        let global = global_with_vim();
        let mut modal = SettingsModal::new(global.clone(), global, false);

        assert!(!press(&mut modal, BUTTON_STORAGE));
        let save = modal
            .take_save_request()
            .expect("the project file is created");
        assert!(save.in_project);
        assert!(save.config.general.vim_mode);
        assert!(!modal.confirming(), "creating a project file asks nothing");
    }

    /// Leaving the project asks first; Cancel, the default answer, changes
    /// nothing.
    #[test]
    fn leaving_the_project_asks_and_cancel_keeps_it() {
        let global = global_with_vim();
        let mut project = global.clone();
        project.general.theme = "dracula".to_string();
        let mut modal = SettingsModal::new(project, global, true);

        press(&mut modal, BUTTON_STORAGE);
        assert!(modal.confirming());
        assert_eq!(modal.selected_button, modal.button_labels().len() - 1);
        modal.press_button();

        assert!(!modal.confirming());
        assert!(modal.stores_in_project());
        assert!(modal.take_save_request().is_none());
    }

    #[test]
    fn discarding_the_project_settings_falls_back_to_the_global_ones() {
        let global = global_with_vim();
        let mut project = global.clone();
        project.general.theme = "dracula".to_string();
        let mut modal = SettingsModal::new(project, global.clone(), true);

        press(&mut modal, BUTTON_STORAGE);
        press(&mut modal, LEAVE_DISCARD);

        let save = modal.take_save_request().expect("the switch is saved");
        assert!(!save.in_project);
        assert_eq!(save.config.general.theme, global.general.theme);
        assert!(save.config.general.vim_mode, "the global settings stay");
    }

    #[test]
    fn moving_the_project_settings_makes_them_global() {
        let global = global_with_vim();
        let mut project = global.clone();
        project.general.theme = "dracula".to_string();
        let mut modal = SettingsModal::new(project, global, true);

        press(&mut modal, BUTTON_STORAGE);
        press(&mut modal, LEAVE_MOVE);

        let save = modal.take_save_request().expect("the switch is saved");
        assert!(!save.in_project);
        assert_eq!(save.config.general.theme, "dracula");

        // A project created afterwards starts from the moved settings.
        press(&mut modal, BUTTON_STORAGE);
        assert!(!modal.reset_available);
    }

    /// Reset asks first, and in a project goes back to the global settings
    /// rather than to the defaults.
    #[test]
    fn reset_in_a_project_restores_the_global_settings() {
        let global = global_with_vim();
        let mut project = global.clone();
        project.general.theme = "dracula".to_string();
        let mut modal = SettingsModal::new(project, global, true);

        press(&mut modal, BUTTON_RESET);
        assert!(modal.confirming());
        assert!(
            modal.take_save_request().is_none(),
            "nothing before the yes"
        );
        press(&mut modal, RESET_CONFIRM);

        let save = modal.take_save_request().expect("the reset is saved");
        assert!(
            save.in_project,
            "a reset does not change where it is stored"
        );
        assert!(save.config.general.vim_mode);
        assert_eq!(save.config.general.theme, Config::default().general.theme);
    }

    /// Reset used to install a raw `Config::default()`, whose keybindings are
    /// all unset — so the Keybindings tab went blank and stayed blank until
    /// the modal was reopened, making it look as though reset had wiped them.
    #[test]
    fn reset_leaves_the_keybinding_list_populated() {
        let mut modal = SettingsModal::new(Config::default(), Config::default(), false);
        modal.config.general.keybindings.quit =
            Some(termide_config::KeyBinding::Single("Alt+F4".to_string()));
        modal.mark_dirty();

        press(&mut modal, BUTTON_RESET);
        press(&mut modal, RESET_CONFIRM);

        let names = kb_binding_names(0);
        let populated = names
            .iter()
            .filter(|name| !get_kb_value(&modal.config, 0, name).is_empty())
            .count();
        assert!(
            populated > 20,
            "defaults should be visible straight away, got {populated} of {}",
            names.len()
        );
        assert_eq!(get_kb_value(&modal.config, 0, "quit"), "Alt+Q");
    }

    #[test]
    fn close_closes() {
        let mut modal = SettingsModal::new(Config::default(), Config::default(), false);
        assert!(press(&mut modal, BUTTON_CLOSE));
    }
}
