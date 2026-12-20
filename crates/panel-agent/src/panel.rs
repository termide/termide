//! The agent panel as a panel of the workspace: drawing, keys, mouse,
//! commands and what the layout asks of it.

use super::*;

impl Panel for AgentPanel {
    fn name(&self) -> &'static str {
        "agent"
    }

    /// `Agent: <name>` for a named conversation, else `Agent: <first
    /// prompt>`, else `Agent: <working directory>`. The `Agent` label is
    /// replaced by a custom agent's own name (capitalized), so parallel panels
    /// running different agents are told apart. Nothing is cut here: the
    /// header cuts the end to the panel's width, keeping the label.
    fn title(&self) -> String {
        let t = termide_i18n::t();
        let label = if self.agent == DEFAULT_AGENT {
            t.panel_agent().to_string()
        } else {
            capitalize(&self.agent)
        };
        let named = self.session.as_ref().and_then(Session::name);
        // A fork's counter goes by the label, where cutting the title from
        // its end leaves it: `Agent (2): Refactor…` keeps the copies of one
        // session apart in narrow panels.
        let (label, named) = match named.map(Session::split_fork_counter) {
            Some((base, Some(n))) => (format!("{label} ({n})"), Some(single_line(base))),
            Some((base, None)) => (label, Some(single_line(base))),
            None => (label, None),
        };
        let subject = named
            .or_else(|| {
                self.transcript.items().iter().find_map(|item| match item {
                    Item::User { text, command, .. } => {
                        Some(single_line(command.as_ref().unwrap_or(text)))
                    }
                    // A task another agent gave this panel names it too.
                    _ => transcript::peer_message_subject(item).map(|s| single_line(&s)),
                })
            })
            .unwrap_or_else(|| self.cwd.to_string_lossy().into_owned());
        format!("{label}: {subject}")
    }

    fn title_cut(&self) -> TitleCut {
        TitleCut::End
    }

    fn needs_attention(&self) -> bool {
        self.attention
    }

    fn context_menu_items(&self) -> Vec<(String, String)> {
        let t = termide_i18n::t();
        // Only actions with no home elsewhere. New/switch/delete sessions also
        // have F-keys, sessions/prompts/agents live in the AI menu, and the
        // model/agent/mode pickers are status-bar chips — none is repeated here.
        // Session info also answers F3 and `/usage`; the assembled prompt is
        // reached with `/prompt`, so neither needs another menu slot beyond this.
        // While the panel follows another agent's task the session is that
        // agent's: only what reads it is offered.
        let entries: &[(&str, &str)] = if self.is_delegate() {
            &[
                (t.agent_session_info(), SESSION_INFO_ACTION),
                (t.agent_save_chat(), SAVE_CHAT_ACTION),
            ]
        } else {
            &[
                (t.agent_session_info(), SESSION_INFO_ACTION),
                (t.agent_review_changes(), REVIEW_ACTION),
                (t.agent_rename(), RENAME_ACTION),
                (t.agent_save_chat(), SAVE_CHAT_ACTION),
                (t.agent_fork_session(), FORK_SESSION_ACTION),
                (t.agent_delete_session(), DELETE_SESSION_ACTION),
            ]
        };
        entries
            .iter()
            .map(|(label, action)| (label.to_string(), action.to_string()))
            .collect()
    }

    fn handle_status_action(&mut self, action: &str) -> Vec<PanelEvent> {
        // While another agent's task runs here, the session, its agent, model
        // and mode are that agent's: only what reads them is offered.
        if self.is_delegate()
            && !matches!(
                action,
                SAVE_CHAT_ACTION | SHOW_PROMPT_ACTION | SESSION_INFO_ACTION
            )
        {
            return Vec::new();
        }
        let t = termide_i18n::t();
        match action {
            RENAME_ACTION => vec![PanelEvent::ShowInput {
                prompt: t.agent_rename_prompt().to_string(),
                initial_value: self
                    .session
                    .as_ref()
                    .and_then(Session::name)
                    .unwrap_or_default()
                    .to_string(),
                on_submit: InputAction::Custom(RENAME_ACTION.to_string()),
            }],
            DELETE_SESSION_ACTION => self.ask_delete_session(),
            FORK_SESSION_ACTION => self.ask_fork_session(None),
            SAVE_CHAT_ACTION => self.save_chat(),
            CONNECTION_ACTION => {
                // Picked from the status bar, a connection only switches.
                self.retry_after_switch = false;
                self.connection_picker()
            }
            // An external agent on its own tools: nothing of ours to list.
            TOOLSET_ACTION if !self.has_toolset() => Vec::new(),
            TOOLSET_ACTION => {
                let groups = self.toolset_groups();
                let prompt = self.toolset_prompt(&groups);
                self.toolset_list_open = true;
                vec![PanelEvent::ShowChecklist {
                    title: t.agent_toolset_title().to_string(),
                    prompt,
                    items: self.toolset_items(),
                    groups,
                    action: TOOLSET_ACTION.to_string(),
                }]
            }
            NEW_SESSION_ACTION => {
                self.switch_session(None);
                vec![PanelEvent::NeedsRedraw]
            }
            RESUME_ACTION => {
                // Listed on a worker; the picker opens when they land.
                self.start_resume_listing();
                vec![PanelEvent::NeedsRedraw]
            }
            PROMPTS_ACTION => self.prompt_picker(),
            UNDO_ACTION => self.ask_undo(),
            REVIEW_ACTION => self.open_review(),
            // An external agent is restarted on any switch, which its tasks
            // in the background hold back: refused before the list. A run in
            // flight is asked about after the pick instead.
            AGENT_ACTION if self.external && !self.is_busy() && self.delegates_refuse_rebuild() => {
                vec![PanelEvent::NeedsRedraw]
            }
            AGENT_ACTION => vec![self.agent_picker()],
            CWD_ACTION => self.ask_change_cwd(),
            MODEL_ACTION if self.external => self.acp_model_picker(),
            MODE_ACTION if self.external && !self.runtime.capabilities().follows_mode => {
                self.notice(
                    Self::prompt_error_text(PromptError::Unsupported),
                    NoticeKind::Warn,
                );
                vec![PanelEvent::NeedsRedraw]
            }
            MODEL_ACTION => self.request_model_list(),
            MODE_ACTION => vec![self.mode_picker()],
            REASONING_ACTION => self.reasoning_action(),
            OPTIONS_ACTION => self.acp_options_action(),
            SHOW_PROMPT_ACTION => match self.write_system_prompt() {
                Ok(path) => vec![PanelEvent::ViewFile(path)],
                Err(error) => {
                    self.notice(
                        termide_i18n::t().agent_notice_cannot_write_prompt_fmt(&error.to_string()),
                        NoticeKind::Error,
                    );
                    vec![PanelEvent::NeedsRedraw]
                }
            },
            SESSION_INFO_ACTION => self.session_summary(),
            _ => vec![],
        }
    }

    fn icon(&self) -> Option<&str> {
        let entry = self
            .agent_entry
            .as_ref()
            .filter(|entry| entry.name == self.agent);
        Some(entry.map_or(AGENT_ICON, AgentEntry::glyph))
    }

    fn width_preference(&self) -> WidthPreference {
        WidthPreference::PreferWide
    }

    fn prepare_render(&mut self, theme: &Theme, config: &Arc<Config>) {
        self.agent_entry();
        self.on_limit = config.ai.on_limit;
        self.colors = ThemeColors::from(theme);
        self.is_light = theme.is_light_theme();
    }

    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext) {
        self.render_panel(area, buf, ctx)
    }

    fn handle_key(&mut self, chord: KeyChord) -> Vec<PanelEvent> {
        self.on_key(chord)
    }

    /// Closing cuts off work under way: a run, or a goal or loop going. It
    /// can be carried on when the session is opened again, but the user
    /// should know it stops.
    fn needs_close_confirmation(&self) -> Option<String> {
        // The tasks it handed over in the background stop with it.
        let delegates = live::background_of(self.panel_id).len();
        if delegates > 0 {
            return Some(termide_i18n::t().agent_close_confirm_delegates_fmt(delegates));
        }
        self.work_under_way()
            .then(|| termide_i18n::t().agent_close_confirm_working().to_string())
    }

    fn captures_escape(&self) -> bool {
        // Esc never closes the panel: it stops what runs, clears the input,
        // and with nothing left to do offers a message to rewind to.
        true
    }

    fn focus_click_acts(&self) -> bool {
        // A click that brings the panel into focus would otherwise select a
        // block or open a recent session from the banner by accident.
        false
    }

    fn handle_scroll(&mut self, delta: i32, _panel_area: Rect) -> Vec<PanelEvent> {
        self.scroll_by(delta);
        vec![PanelEvent::NeedsRedraw]
    }

    fn handle_wheel(&mut self, event: MouseEvent, delta: i32, panel_area: Rect) -> Vec<PanelEvent> {
        // Shift+wheel over a diagram too wide for the panel pans it.
        if event.modifiers.contains(KeyModifiers::SHIFT) {
            if let Some(spot) = self.diagram_under(event.column, event.row) {
                return self.pan_diagram(&spot, delta as isize * pan::WHEEL_STEP as isize);
            }
        }
        self.handle_scroll(delta, panel_area)
    }

    fn handle_mouse(&mut self, event: MouseEvent, _panel_area: Rect) -> Vec<PanelEvent> {
        self.on_mouse(event)
    }

    fn tick(&mut self) -> Vec<PanelEvent> {
        self.on_tick()
    }

    fn busy(&self) -> Option<(&str, Instant)> {
        self.listing_busy()
    }

    fn handle_command(&mut self, cmd: PanelCommand<'_>) -> CommandResult {
        // A paste would type into an input that takes nothing while another
        // agent's task runs here.
        if self.is_delegate()
            && matches!(
                cmd,
                PanelCommand::Paste | PanelCommand::PasteText { .. } | PanelCommand::Cut
            )
        {
            return CommandResult::Handled(false);
        }
        // An answer being typed to a question takes the clipboard, not the
        // prompt below it.
        if let Some(result) = self.answer_clipboard(&cmd) {
            return result;
        }
        match cmd {
            // The settings moved the connection this panel runs on: take them,
            // or wait for the run to end. Redraw only when something moved, so
            // a panel on an untouched connection stays put.
            PanelCommand::RefreshAiConnection => {
                CommandResult::NeedsRedraw(self.refresh_connection())
            }
            // The session search's query takes a paste as plain text, on one
            // line, and the list follows it.
            PanelCommand::Paste if self.session_search_on() => {
                match termide_ui::clipboard::paste().filter(|text| !text.is_empty()) {
                    Some(text) => {
                        self.search_paste(&text);
                        CommandResult::Handled(true)
                    }
                    None => CommandResult::Handled(false),
                }
            }
            PanelCommand::PasteText { text } if self.session_search_on() => {
                self.search_paste(&text);
                CommandResult::NeedsRedraw(true)
            }
            PanelCommand::Cut if self.session_search_on() => {
                let cut = !self.chat_focus && self.cut_input_selection();
                if cut {
                    self.after_search_edit();
                }
                CommandResult::Handled(cut)
            }
            PanelCommand::Paste if !self.chat_focus => match self.paste_clipboard() {
                true => {
                    self.after_edit();
                    CommandResult::Handled(true)
                }
                false => CommandResult::Handled(false),
            },
            // An empty paste is what some terminals send for a clipboard that
            // holds only a picture, which they cannot type: read it here.
            PanelCommand::PasteText { text } if text.is_empty() => {
                match termide_ui::clipboard::paste_picture() {
                    Some(picture) => {
                        self.attach_picture(picture);
                        self.after_edit();
                        CommandResult::NeedsRedraw(true)
                    }
                    None => CommandResult::Handled(false),
                }
            }
            PanelCommand::PasteText { text } => {
                self.paste(&text);
                self.after_edit();
                CommandResult::NeedsRedraw(true)
            }
            // Copy takes the chat block while the chat holds focus, and the
            // prompt's selection while the input does.
            PanelCommand::Copy => {
                if self.copy_text_selection() {
                    CommandResult::Handled(true)
                } else if self.chat_focus {
                    match self.selected_block_text() {
                        Some(text) if !text.trim().is_empty() => {
                            self.copy_text(&text);
                            CommandResult::Handled(true)
                        }
                        _ => CommandResult::Handled(false),
                    }
                } else {
                    CommandResult::Handled(self.copy_input_selection())
                }
            }
            PanelCommand::Cut if !self.chat_focus => {
                CommandResult::Handled(self.cut_input_selection())
            }
            PanelCommand::ChecklistDone { action, checked } if action == TOOLSET_ACTION => {
                self.toolset_list_open = false;
                self.apply_toolset(&checked);
                self.pending_events.push(PanelEvent::NeedsRedraw);
                CommandResult::Handled(true)
            }
            PanelCommand::ChecklistButton { action, id } if action == TOOLSET_ACTION => {
                // The list stays open: it is brought up to date with what the
                // button did.
                self.press_toolset_button(&id);
                if self.toolset_list_open {
                    let refresh = self.toolset_refresh();
                    self.pending_events.push(refresh);
                }
                self.pending_events.push(PanelEvent::NeedsRedraw);
                CommandResult::Handled(true)
            }
            PanelCommand::SelectionMade { action, index } if action == RESUME_ACTION => {
                CommandResult::Handled(self.resume_choice(index))
            }
            PanelCommand::SelectionMade { action, index } if action == PROMPTS_ACTION => {
                let choice = self.prompt_choices.get(index).cloned();
                self.prompt_choices.clear();
                if let Some(template) = choice {
                    self.set_input(&format!("/{} ", template.name));
                    self.after_edit();
                }
                CommandResult::Handled(true)
            }
            PanelCommand::SelectionMade { action, index } if action == AGENT_ACTION => {
                let choice = self.agent_choices.get(index).cloned();
                self.agent_choices.clear();
                let switched =
                    choice.is_some_and(|name| self.pick(|panel| panel.switch_agent(&name)));
                CommandResult::Handled(switched)
            }
            PanelCommand::SelectionMade { action, index }
                if (action == REASONING_ACTION || action == OPTION_VALUE_ACTION)
                    && self.acp_option_choice.is_some() =>
            {
                if let Some(option) = self.acp_option_choice.take() {
                    if let Some(value) = option.values.get(index).map(|v| v.id.clone()) {
                        self.set_acp_option(&option, &value);
                    }
                }
                CommandResult::Handled(true)
            }
            PanelCommand::SelectionMade { action, index } if action == OPTIONS_ACTION => {
                let choice = std::mem::take(&mut self.acp_option_list)
                    .into_iter()
                    .nth(index);
                if let Some(option) = choice {
                    let events = self.acp_option_picker(option);
                    self.pending_events.extend(events);
                }
                CommandResult::Handled(true)
            }
            PanelCommand::SelectionMade { action, index } if action == REASONING_ACTION => {
                let level = self.thinking_levels().get(index).copied();
                CommandResult::Handled(level.is_some_and(|level| self.set_thinking(level)))
            }
            PanelCommand::SelectionMade { action, index } if action == MODE_ACTION => {
                if let Some(mode) = Mode::ALL.get(index).copied() {
                    let event = self.set_mode(mode);
                    self.pending_events.push(event);
                }
                CommandResult::Handled(true)
            }
            PanelCommand::SelectionMade { action, index }
                if action == MODEL_ACTION && self.external =>
            {
                let choice = self.acp_models.get(index).cloned();
                self.acp_models.clear();
                if let Some(model) = choice {
                    self.pick(|panel| {
                        panel.select_acp_model(&model.id);
                        true
                    });
                }
                CommandResult::Handled(true)
            }
            PanelCommand::SelectionMade { action, index } if action == CACHE_LOSS_ACTION => {
                self.cache_loss_answered(index == 0);
                self.pending_events.push(PanelEvent::NeedsRedraw);
                CommandResult::Handled(true)
            }
            PanelCommand::SelectionMade { action, index } if action == CONNECTION_WHEN_ACTION => {
                if let Some(switch) = self.switch_ask.take() {
                    self.defer_switch(switch, index == 0);
                }
                self.pending_events.push(PanelEvent::NeedsRedraw);
                CommandResult::Handled(true)
            }
            PanelCommand::SelectionMade { action, index } if action == CONNECTION_ACTION => {
                let retry = std::mem::take(&mut self.retry_after_switch);
                if let Some(entry) = self.connection_choices.get(index).cloned() {
                    self.pick(|panel| {
                        panel.connection_picked(&entry.name, retry);
                        true
                    });
                }
                self.connection_choices.clear();
                self.pending_events.push(PanelEvent::NeedsRedraw);
                CommandResult::Handled(true)
            }
            PanelCommand::SelectionMade { action, index } if action == MODEL_ACTION => {
                let choice = self.model_choices.get(index).cloned();
                self.model_choices.clear();
                match choice {
                    Some(model) => {
                        self.pick(|panel| panel.switch_model(&model.id, model.context_window));
                    }
                    // The entry after the list: type an id instead.
                    None => {
                        let event = self.model_input();
                        self.pending_events.push(event);
                    }
                }
                CommandResult::Handled(true)
            }
            PanelCommand::InputSubmitted { action, text } if action == MODEL_INPUT_ACTION => {
                CommandResult::Handled(self.pick(|panel| panel.switch_model(&text, None)))
            }
            PanelCommand::InputSubmitted { action, text } if action == RENAME_ACTION => {
                CommandResult::Handled(self.rename_session(&text))
            }
            PanelCommand::InputSubmitted { action, text } if action == RENAME_RECENT_ACTION => {
                let events = self.perform_rename_recent_session(&text);
                self.pending_events.extend(events);
                CommandResult::Handled(true)
            }
            PanelCommand::Confirmed { action } if action == TAKE_OVER_ACTION => {
                let events = self.take_over();
                self.pending_events.extend(events);
                CommandResult::Handled(true)
            }
            PanelCommand::Confirmed { action } if action == STOP_WATCHED_ACTION => {
                let events = self.stop_watched();
                self.pending_events.extend(events);
                CommandResult::Handled(true)
            }
            PanelCommand::Confirmed { action } if action.starts_with(STOP_TASK_ACTION) => {
                live::stop(self.panel_id, &action[STOP_TASK_ACTION.len()..]);
                CommandResult::Handled(true)
            }
            // The user gave a parked delegate's task up: it waits no longer,
            // and the panel's agent is told it did not finish.
            PanelCommand::Confirmed { action } if action.starts_with(GIVE_UP_PARKED_ACTION) => {
                let call = &action[GIVE_UP_PARKED_ACTION.len()..];
                self.give_up_parked(call);
                CommandResult::Handled(true)
            }
            PanelCommand::Confirmed { action } if action.starts_with(CLOSE_TERMINAL_ACTION) => {
                self.close_terminal(&action[CLOSE_TERMINAL_ACTION.len()..]);
                CommandResult::Handled(true)
            }
            PanelCommand::Confirmed { action } if action.starts_with(STOP_CALL_ACTION) => {
                self.runtime
                    .stop_background_call(&action[STOP_CALL_ACTION.len()..]);
                CommandResult::Handled(true)
            }
            PanelCommand::Confirmed { action } if action == DELETE_SESSION_ACTION => {
                self.perform_delete_session();
                CommandResult::Handled(true)
            }
            PanelCommand::Confirmed { action } if action == FORK_SESSION_ACTION => {
                let events = self.perform_fork_session();
                self.pending_events.extend(events);
                CommandResult::Handled(true)
            }
            PanelCommand::Confirmed { action } if action == DELETE_RECENT_ACTION => {
                let events = self.perform_delete_recent_session();
                self.pending_events.extend(events);
                CommandResult::Handled(true)
            }
            PanelCommand::SetHostFocus { focused } => {
                self.host_focused = focused;
                CommandResult::None
            }
            PanelCommand::GetScrollBars => CommandResult::ScrollBars(self.scrollbars),
            PanelCommand::SetScrollOffset { axis, offset } => {
                if axis == ScrollAxis::Vertical && self.banner_shown() {
                    self.banner_top = offset.min(self.banner_max_top());
                } else if axis == ScrollAxis::Vertical {
                    self.top = offset.min(self.max_top());
                    self.follow = self.top >= self.max_top();
                }
                CommandResult::NeedsRedraw(true)
            }
            _ => CommandResult::None,
        }
    }

    fn status_segments(&self) -> Vec<StatusSegment> {
        self.segments()
    }

    fn has_running_processes(&self) -> bool {
        self.is_busy()
    }

    /// The working directory and the session log, which is all a restore
    /// needs: the model is in the log and the rest comes from the config.
    /// A log nothing was sent in is deleted as the panel closes, so it is not
    /// named — a restore would find it gone — and what was set up on it is
    /// saved instead.
    fn to_state(&self, _session_dir: &std::path::Path) -> Option<termide_core::PanelState> {
        Some(termide_core::PanelState::Agent {
            cwd: self.cwd.clone(),
            session: self
                .session
                .as_ref()
                .filter(|session| !session.is_empty())
                .map(|session| session.path().to_path_buf()),
            agent: (self.agent != DEFAULT_AGENT).then(|| self.agent.clone()),
            setup: self.unsent_setup(),
        })
    }

    fn kill_processes(&mut self) {
        self.runtime.abort();
    }

    fn get_working_directory(&self) -> Option<PathBuf> {
        Some(self.cwd.clone())
    }
}
