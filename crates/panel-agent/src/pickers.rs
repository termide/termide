//! The model, mode, agent, connection and prompt pickers, and the switches
//! they drive.

use std::sync::Arc;

use termide_agent_core::{
    BackendOption, Mode, ModelInfo, ModelSpec, PromptError, Reconnect, ReviewerSetup,
    ThinkingLevel, MODEL_OPTION,
};
use termide_core::model_label::model_labels;
use termide_core::{InputAction, PanelEvent, SelectAction};

use crate::acp_choices::AcpChoices;
use crate::pending::Pending;
use crate::pending_switch::{CacheLoss, RunSwitch};
use crate::runtime::{acp_choices, spawn_model_list};
use crate::toolset_state::OfferedLists;
use crate::{
    format_tokens, provider_label, AgentPanel, ConnectionChoice, NoticeKind, AGENT_ACTION,
    CACHE_LOSS_ACTION, CONNECTION_ACTION, CONNECTION_WHEN_ACTION, MODEL_ACTION, MODEL_INPUT_ACTION,
    MODE_ACTION, OPTIONS_ACTION, OPTION_VALUE_ACTION, PROMPTS_ACTION, REASONING_ACTION,
};

/// The model a panel switched to an agent runs.
pub(crate) enum SwitchModel {
    /// The connection's, which the panel moves to.
    Connection,
    /// The one the agent's definition names, else the one in use.
    Definition,
    /// The one the agent's route names on the connection in use.
    Routed(String),
}

/// Picker prefix: `●` on the current entry, blank otherwise.
pub(crate) fn current_mark(current: bool) -> &'static str {
    if current {
        "● "
    } else {
        "  "
    }
}

impl AgentPanel {
    /// Offer the endpoint's models. The list is fetched off the UI thread
    /// and the picker opens from `tick()` when it arrives; an endpoint that
    /// cannot list models falls back to a typed id.
    pub(crate) fn request_model_list(&mut self) -> Vec<PanelEvent> {
        if self.model_fetch.is_some() {
            return vec![];
        }
        self.model_fetch = Some(spawn_model_list(Arc::clone(&self.provider)));
        vec![PanelEvent::SetStatusMessage {
            message: termide_i18n::t().agent_models_loading().to_string(),
            is_error: false,
        }]
    }

    pub(crate) fn model_picker(&mut self, result: Result<Vec<ModelInfo>, String>) -> PanelEvent {
        let t = termide_i18n::t();
        let mut models = match result {
            Ok(models) => models,
            Err(error) => {
                self.notice(
                    termide_i18n::t().agent_notice_model_list_unavailable_fmt(&error.to_string()),
                    NoticeKind::Info,
                );
                Vec::new()
            }
        };
        if models.is_empty() {
            return self.model_input();
        }
        if !models.iter().any(|m| m.id == self.model.id) {
            models.insert(
                0,
                ModelInfo {
                    id: self.model.id.clone(),
                    name: None,
                    context_window: None,
                },
            );
        }
        let listed: Vec<(&str, Option<&str>)> = models
            .iter()
            .map(|m| (m.id.as_str(), m.name.as_deref()))
            .collect();
        let mut options: Vec<String> = model_labels(&listed)
            .into_iter()
            .zip(&models)
            .map(|(label, m)| format!("{}{label}", current_mark(m.id == self.model.id)))
            .collect();
        options.push(format!("  {}", t.agent_model_other()));
        // The chip names the model from this list until the connection changes.
        self.model_names = models.clone();
        self.model_choices = models;
        PanelEvent::ShowSelect {
            title: t.agent_change_model().to_string(),
            options,
            on_select: SelectAction::Custom(MODEL_ACTION.to_string()),
        }
    }

    /// The model picker for an external (ACP) agent: the models it advertised,
    /// current marked, switched over ACP rather than through the built-in loop.
    pub(crate) fn acp_model_picker(&mut self) -> Vec<PanelEvent> {
        let t = termide_i18n::t();
        // Its models are not known until the agent has started.
        if self.runtime.is_starting() {
            return Vec::new();
        }
        let models = self.runtime.available_models();
        if models.is_empty() {
            self.notice(
                termide_i18n::t().agent_notice_no_model_choices(),
                NoticeKind::Info,
            );
            return vec![PanelEvent::NeedsRedraw];
        }
        let current = self.runtime.current_model();
        let listed: Vec<(&str, Option<&str>)> = models
            .iter()
            .map(|m| (m.id.as_str(), Some(m.name.as_str())))
            .collect();
        let options = model_labels(&listed)
            .into_iter()
            .zip(&models)
            .map(|(label, m)| {
                let mark = current_mark(current.as_deref() == Some(m.id.as_str()));
                format!("{mark}{label}")
            })
            .collect();
        self.acp.offer_models(models);
        vec![PanelEvent::ShowSelect {
            title: t.agent_change_model().to_string(),
            options,
            on_select: SelectAction::Custom(MODEL_ACTION.to_string()),
        }]
    }

    /// Switch the external agent's model — during a run too, which the
    /// agent applies as soon as it can — and remember it in the session.
    /// An agent that is waited on is asked off the UI thread: the tick takes
    /// the outcome (see [`Self::take_choice_outcomes`]).
    pub(crate) fn select_acp_model(&mut self, id: &str) {
        if id != self.model.id
            && self.hold_for_cache(CacheLoss::AgentModel(id.to_string()), &self.model_name(id))
        {
            return;
        }
        if let Some(result) = self
            .runtime
            .choose(MODEL_OPTION.to_string(), id.to_string())
        {
            self.acp_model_chosen(id, result);
        }
    }

    /// The model `id` the user picked was taken, or refused.
    fn acp_model_chosen(&mut self, id: &str, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.model.id = id.to_string();
                self.record_agent_option(MODEL_OPTION, id);
                if !self.is_fresh() {
                    self.notice(
                        termide_i18n::t().agent_notice_model_fmt(&self.model_name(id)),
                        NoticeKind::Info,
                    );
                }
            }
            Err(error) => self.notice(
                termide_i18n::t().agent_notice_cannot_switch_model_fmt(&error),
                NoticeKind::Warn,
            ),
        }
    }

    /// The external agent's reasoning setting (ACP's `thought_level`), shown
    /// on the Reasoning chip.
    pub(crate) fn acp_thought_option(&self) -> Option<&BackendOption> {
        if !self.external {
            return None;
        }
        self.acp
            .options()
            .iter()
            .find(|option| option.is("thought_level"))
    }

    /// The external agent's other settings, for the Options chip: all but
    /// its reasoning, and but its own modes when termide's mode is mapped
    /// onto them or judges its calls.
    pub(crate) fn acp_extra_options(&self) -> Vec<&BackendOption> {
        if !self.external {
            return Vec::new();
        }
        let mapped = self.runtime.capabilities().follows_mode;
        self.acp
            .options()
            .iter()
            .filter(|option| !option.is("thought_level"))
            .filter(|option| {
                !(mapped
                    && (option.is("mode")
                        || option.id == "mode"
                        || option.id == "collaboration_mode"
                        || option.is("collaboration_mode")))
            })
            .collect()
    }

    /// The values of one of the external agent's settings, current marked.
    pub(crate) fn acp_option_picker(&mut self, option: BackendOption) -> Vec<PanelEvent> {
        let options = option
            .values
            .iter()
            .map(|value| format!("{}{}", current_mark(value.id == option.current), value.name))
            .collect();
        let title = if option.is("thought_level") {
            termide_i18n::t().agent_change_reasoning().to_string()
        } else {
            option.name.clone()
        };
        let action = if option.is("thought_level") {
            REASONING_ACTION
        } else {
            OPTION_VALUE_ACTION
        };
        self.acp.offer_values(option);
        vec![PanelEvent::ShowSelect {
            title,
            options,
            on_select: SelectAction::Custom(action.to_string()),
        }]
    }

    /// The Options chip: the one setting's values straight away, or the
    /// settings to pick one from.
    pub(crate) fn acp_options_action(&mut self) -> Vec<PanelEvent> {
        let mut extra: Vec<BackendOption> = self.acp_extra_options().into_iter().cloned().collect();
        if extra.len() <= 1 {
            return extra
                .pop()
                .map(|option| self.acp_option_picker(option))
                .unwrap_or_default();
        }
        let options = extra
            .iter()
            .map(|option| format!("  {}: {}", option.name, option.current_name()))
            .collect();
        self.acp.offer_options(extra);
        vec![PanelEvent::ShowSelect {
            title: termide_i18n::t().agent_change_option().to_string(),
            options,
            on_select: SelectAction::Custom(OPTIONS_ACTION.to_string()),
        }]
    }

    /// Set the external agent's setting `id` to `value` — during a run too —
    /// and remember it in the session; asked off the UI thread as the model
    /// is (see [`Self::select_acp_model`]).
    pub(crate) fn set_acp_option(&mut self, option: &BackendOption, value: &str) {
        if let Some(result) = self.runtime.choose(option.id.clone(), value.to_string()) {
            self.acp_option_chosen(option.clone(), value, result);
        }
    }

    /// Setting `option` to `value`, as the user picked it, was taken, or
    /// refused.
    fn acp_option_chosen(
        &mut self,
        option: BackendOption,
        value: &str,
        result: Result<(), String>,
    ) {
        match result {
            Ok(()) => {
                self.acp.set_options(self.runtime.config_options());
                self.record_agent_option(&option.id, value);
                let name = option
                    .values
                    .iter()
                    .find(|v| v.id == value)
                    .map_or(value, |v| v.name.as_str());
                self.notice(
                    termide_i18n::t().agent_notice_option_fmt(&option.name, name),
                    NoticeKind::Info,
                );
            }
            Err(error) => self.notice(
                termide_i18n::t().agent_notice_cannot_set_option_fmt(&error),
                NoticeKind::Warn,
            ),
        }
    }

    /// Report the user's picks the agent settled since the last tick;
    /// whether there were any, for a redraw.
    pub(crate) fn take_choice_outcomes(&mut self) -> bool {
        let outcomes = self.runtime.choice_outcomes();
        for outcome in &outcomes {
            if outcome.id == MODEL_OPTION {
                self.acp_model_chosen(&outcome.value, outcome.result.clone());
            } else {
                // Named as the agent stated it when picked; the settings
                // may since have changed with the reply.
                let option = self
                    .acp
                    .options()
                    .iter()
                    .find(|o| o.id == outcome.id)
                    .cloned()
                    .unwrap_or_else(|| BackendOption {
                        id: outcome.id.clone(),
                        name: outcome.id.clone(),
                        category: None,
                        current: String::new(),
                        values: Vec::new(),
                    });
                self.acp_option_chosen(option, &outcome.value, outcome.result.clone());
            }
        }
        !outcomes.is_empty()
    }

    fn record_agent_option(&mut self, option: &str, value: &str) {
        if let Some(session) = &mut self.session {
            if let Err(error) = session.append_agent_option(option, value) {
                log::warn!("agent session write failed: {error}");
            }
        }
    }

    /// Ask the external agent, once it stated its models and settings, for
    /// those the session picked (or the configuration pre-selects). The
    /// backend asks for the model first and judges each setting by what the
    /// agent states after it, leaving a value it no longer offers as the
    /// agent has it; where the agent's answers are waited for it asks off
    /// the UI thread, and the tick takes the model and the settings once
    /// they change.
    pub(crate) fn apply_acp_choices(&mut self, choices: Vec<(String, String)>) {
        self.runtime.apply_choices(choices);
        self.acp.set_options(self.runtime.config_options());
    }

    pub(crate) fn model_input(&self) -> PanelEvent {
        PanelEvent::ShowInput {
            prompt: termide_i18n::t().agent_model_prompt().to_string(),
            initial_value: self.model.id.clone(),
            on_submit: InputAction::Custom(MODEL_INPUT_ACTION.to_string()),
        }
    }

    pub(crate) fn mode_picker(&self) -> PanelEvent {
        let t = termide_i18n::t();
        let current = self.mode.get();
        let options = Mode::ALL
            .iter()
            .map(|mode| {
                let text = match mode {
                    Mode::Ask => t.agent_mode_ask(),
                    Mode::Plan => t.agent_mode_plan(),
                    Mode::Edit => t.agent_mode_edit(),
                    Mode::Configured => t.agent_mode_configured(),
                    Mode::Auto => t.agent_mode_auto(),
                    Mode::All => t.agent_mode_all(),
                };
                format!("{}{text}", current_mark(*mode == current))
            })
            .collect();
        PanelEvent::ShowSelect {
            title: t.agent_change_mode().to_string(),
            options,
            on_select: SelectAction::Custom(MODE_ACTION.to_string()),
        }
    }

    /// Switch the permission mode. The handle is shared with the hooks, so
    /// a run in flight sees the new mode at its next tool call.
    pub(crate) fn set_mode(&mut self, mode: Mode) -> PanelEvent {
        let was_plan = self.mode.get() == Mode::Plan;
        self.mode.set(mode);
        self.rules.mode = mode;
        self.catalog.set_mode(mode);
        self.runtime.set_mode(mode);
        self.log_mode(mode);
        if was_plan != (mode == Mode::Plan) {
            self.sync_system_prompt();
        }
        // The mode's chip shows it; a status message would cover the chip.
        log::info!("agent permission mode: {}", mode.label());
        PanelEvent::NeedsRedraw
    }

    /// Record `mode` in the session log when it is not the mode the log
    /// holds already, so a reopened session goes on under it.
    pub(crate) fn log_mode(&mut self, mode: Mode) {
        if let Some(session) = &mut self.session {
            if session.current_mode() == Some(mode) {
                return;
            }
            if let Err(error) = session.append_mode_change(mode) {
                log::warn!("agent session write failed: {error}");
            }
        }
    }

    /// Offer the prompt templates; choosing one puts `/<name> ` into the
    /// input so arguments can follow.
    pub(crate) fn prompt_picker(&mut self) -> Vec<PanelEvent> {
        let t = termide_i18n::t();
        let prompts = self.catalog.prompts();
        if prompts.is_empty() {
            return vec![PanelEvent::SetStatusMessage {
                message: t.agent_no_prompts().to_string(),
                is_error: false,
            }];
        }
        let options = prompts
            .iter()
            .map(|p| {
                let mut line = format!("/{}", p.name);
                if !p.argument_hint.is_empty() {
                    line.push(' ');
                    line.push_str(&p.argument_hint);
                }
                if !p.description.is_empty() {
                    line.push_str(" · ");
                    line.push_str(&p.description);
                }
                line
            })
            .collect();
        self.prompt_choices = prompts;
        vec![PanelEvent::ShowSelect {
            title: t.agent_prompts().to_string(),
            options,
            on_select: SelectAction::Custom(PROMPTS_ACTION.to_string()),
        }]
    }

    pub(crate) fn agent_picker(&mut self) -> PanelEvent {
        let t = termide_i18n::t();
        let entries = self.catalog.list();
        let options = entries
            .iter()
            .map(|entry| {
                let mut line = current_mark(entry.name == self.agent).to_string();
                // The icon only where the panel headers show icons.
                if termide_core::terminal_caps::use_emoji_icons() {
                    line.push_str(entry.glyph());
                    line.push(' ');
                }
                line.push_str(&entry.name);
                if !entry.description.is_empty() {
                    line.push_str(" · ");
                    line.push_str(&entry.description);
                }
                line
            })
            .collect();
        self.agent_choices = entries.into_iter().map(|entry| entry.name).collect();
        PanelEvent::ShowSelect {
            title: t.agent_change_agent().to_string(),
            options,
            on_select: SelectAction::Custom(AGENT_ACTION.to_string()),
        }
    }

    /// Continue the session as another agent: its prompt and tools, and its
    /// model and mode when the definition names them. A run of the built-in
    /// loop in flight takes them at its next step; a switch to or from an
    /// external agent, which restarts the session, asks whether to wait for
    /// the run's end or stop it.
    ///
    /// An agent routed to a connection moves the panel there once it is
    /// switched to, the route's model and reasoning level with it; the model
    /// its definition names is then that connection's, not the one left.
    pub(crate) fn switch_agent(&mut self, name: &str) -> bool {
        let connections = self.connections.clone();
        let routed = connections
            .as_ref()
            .and_then(|connections| connections.connection_of(name))
            .filter(|connection| *connection != self.connection);
        // Staying, the route's model and level apply on this connection.
        let here = match (&connections, &routed) {
            (Some(connections), None) => connections.route_here(&self.connection, name),
            _ => crate::RouteHere::default(),
        };
        if let Some(missing) = &here.missing {
            self.notice(
                termide_i18n::t().agent_notice_no_connection_fmt(missing),
                NoticeKind::Warn,
            );
        }
        let model = match (&routed, here.model) {
            (Some(_), _) => SwitchModel::Connection,
            (None, Some(model)) => SwitchModel::Routed(model),
            (None, None) => SwitchModel::Definition,
        };
        if !self.switch_agent_here(name, model) {
            return false;
        }
        if let Some(level) = here.thinking.filter(|level| *level != self.model.thinking) {
            self.set_thinking(level);
        }
        if let Some(connection) = routed {
            // A switch that waits (a run in flight, the cache) asks, as one
            // the user picks does.
            self.switch_connection(&connection);
        }
        true
    }

    /// [`Self::switch_agent`] on the connection in use, with `model`.
    fn switch_agent_here(&mut self, name: &str, model: SwitchModel) -> bool {
        if name == self.agent {
            // A pick back to the one in use drops a switch waiting for the
            // run's end or its next step.
            self.switch.take_deferred_agent();
            self.drop_step_switch();
            return true;
        }
        let Some(mut profile) = self.catalog.resolve_without(name, self.toolset.off()) else {
            self.notice(
                termide_i18n::t().agent_notice_no_agent_fmt(name),
                NoticeKind::Warn,
            );
            return false;
        };
        match model {
            SwitchModel::Connection => profile.model = None,
            SwitchModel::Routed(routed) => profile.model = Some(routed),
            SwitchModel::Definition => {}
        }
        // An external agent, or leaving one: the runtime is rebuilt on the
        // same session log, which is replayed into the transcript only.
        if profile.backend.is_some() || self.external {
            // A run in flight cannot be handed over: asked whether the
            // switch waits for its end or stops it.
            if self.is_busy() {
                self.ask_when_to_switch(RunSwitch::Agent(name.into()), name);
                return false;
            }
            if self.rebuild_refused() || self.hold_for_cache(CacheLoss::Agent(name.into()), name) {
                return false;
            }
            // Whichever agent the run waited to restart on, this one wins.
            self.switch.take_deferred_agent();
            if let Some(session) = &mut self.session {
                if let Err(error) = session.append_agent_change(name) {
                    log::warn!("agent session write failed: {error}");
                }
            }
            self.agent = name.to_string();
            self.system_prompt = profile.system_prompt;
            self.tools = profile.tools;
            // Its own lists too: the rebuild below resolves no profile when
            // the session switched nothing off since the last one.
            let offer = OfferedLists {
                tools: profile.offered,
                skills: profile.skills,
            };
            self.toolset.take_profile(offer, profile.late_tools);
            // The connection's CLI agent wins over the definition's, as
            // when a session opens: a switch on it stays on it.
            self.backend = self.provider_backend.clone().or(profile.backend);
            if let Some(mode) = profile.mode {
                self.rules.mode = mode;
                self.log_mode(mode);
            }
            if self.rebuild_keeping_prompt() {
                if let Some(id) = profile.model {
                    self.start_on_model(id);
                }
            }
            if !self.is_fresh() {
                self.notice(
                    termide_i18n::t().agent_notice_agent_fmt(name),
                    NoticeKind::Info,
                );
            }
            return true;
        }
        let model = match profile.model {
            Some(id) if id != self.model.id => ModelSpec {
                id,
                ..self.model.clone()
            },
            _ => self.model.clone(),
        };
        if self.hold_for_cache(CacheLoss::Agent(name.into()), name) {
            return false;
        }
        self.switch.take_deferred_agent();
        let mode_after = profile.mode.unwrap_or(self.mode.get());
        let prompt = if mode_after == Mode::Plan {
            self.runtime_config
                .plan_prompt
                .apply(&profile.system_prompt)
        } else {
            profile.system_prompt.clone()
        };
        let tools = profile.tools.clone();
        let worker_model = model.clone();
        let update = self.runtime.update(Box::new(move |agent| {
            agent.set_system_prompt(prompt);
            *agent.tools_mut() = tools;
            agent.set_model(worker_model);
        }));
        // A run in flight takes the agent at its next step.
        let in_run = matches!(update, Err(PromptError::Busy));
        if in_run && model.id != self.model.id {
            if let Err(error) = self.runtime.set_model(model.clone()) {
                self.notice(
                    termide_i18n::t()
                        .agent_notice_cannot_switch_agent_fmt(&Self::prompt_error_text(error)),
                    NoticeKind::Warn,
                );
                return false;
            }
        }
        if let Err(error) = update.or_else(|error| if in_run { Ok(()) } else { Err(error) }) {
            self.notice(
                termide_i18n::t()
                    .agent_notice_cannot_switch_agent_fmt(&Self::prompt_error_text(error)),
                NoticeKind::Warn,
            );
            return false;
        }
        if model.id != self.model.id {
            if let Some(session) = &mut self.session {
                if let Err(error) = session.append_model_change(
                    self.provider_kind.as_str(),
                    &model.id,
                    Some(model.context_window),
                ) {
                    log::warn!("agent session write failed: {error}");
                }
            }
        }
        self.queue_model(model, in_run);
        // The new agent's prompt is built without what the session switched
        // off (the cache is lost anyway), and it offers its own lists.
        let offer = OfferedLists {
            tools: profile.offered,
            skills: profile.skills,
        };
        self.toolset.take_profile(offer, profile.late_tools);
        if let Some(session) = &mut self.session {
            if let Err(error) = session.append_agent_change(name) {
                log::warn!("agent session write failed: {error}");
            }
        }
        if let Some(mode) = profile.mode {
            self.mode.set(mode);
            self.rules.mode = mode;
            self.catalog.set_mode(mode);
            self.log_mode(mode);
        }
        let t = termide_i18n::t();
        if in_run {
            // The run keeps the prompt and tools it has until its next step
            // takes the refit, which carries the new agent's whatever
            // becomes of the cache; at the run's end the panel hands them
            // over itself.
            self.switch.queue_agent(&self.agent);
            self.agent = name.to_string();
            self.toolset.mark_stale();
            self.restage_refit();
            self.notice(t.agent_notice_agent_next_step_fmt(name), NoticeKind::Info);
            return true;
        }
        self.system_prompt = profile.system_prompt;
        self.tools = profile.tools;
        self.toolset.context_built();
        self.restage_refit();
        self.agent = name.to_string();
        if !self.is_fresh() {
            self.notice(t.agent_notice_agent_fmt(name), NoticeKind::Info);
        }
        true
    }

    /// Run the agent just started by a switch on `id`, the model its
    /// definition or its route names: the start took the session's own. An
    /// external agent is asked for it once it states its models. The
    /// session's log keeps it either way, an external agent's among its
    /// settings: started again on the session, it is asked for it anew.
    fn start_on_model(&mut self, id: String) {
        if self.external {
            self.record_agent_option(MODEL_OPTION, &id);
            self.acp = AcpChoices::new(acp_choices(
                true,
                Some(id),
                &self.connection_settings.reasoning,
                self.session.as_ref(),
            ));
            return;
        }
        if id == self.model.id {
            return;
        }
        let model = ModelSpec {
            id,
            ..self.model.clone()
        };
        if let Err(error) = self.runtime.set_model(model.clone()) {
            self.notice(
                termide_i18n::t()
                    .agent_notice_cannot_switch_model_fmt(&Self::prompt_error_text(error)),
                NoticeKind::Warn,
            );
            return;
        }
        if let Some(session) = &mut self.session {
            if let Err(error) = session.append_model_change(
                self.provider_kind.as_str(),
                &model.id,
                Some(model.context_window),
            ) {
                log::warn!("agent session write failed: {error}");
            }
        }
        self.model = model;
    }

    /// Run the session on connection `name`: its endpoint and its
    /// model, the rest of the session kept. The agent restarts on the same
    /// log, so a built-in loop carries the conversation over, and a CLI
    /// agent is told a recap of it, as on an agent switch.
    ///
    /// The built-in loop moving to another built-in connection is not
    /// restarted when that would lose something: a run in flight moves at
    /// its next step, and a paused run or one with tasks handed over in the
    /// background moves where it stands.
    pub(crate) fn switch_connection(&mut self, name: &str) -> bool {
        if name == self.connection {
            // A pick back to the one in use drops a switch waiting for the
            // run's end or its next step.
            self.switch.take_deferred_connection();
            self.drop_step_switch();
            return true;
        }
        let t = termide_i18n::t();
        let Some(connections) = self.connections.clone() else {
            return false;
        };
        let holding =
            self.is_busy() || self.paused || !crate::live::background_of(self.panel_id).is_empty();
        let Some(choice) = connections.build(name, &self.agent) else {
            self.notice(t.agent_notice_no_connection_fmt(name), NoticeKind::Warn);
            return false;
        };
        let backend = choice.backend.clone().or_else(|| {
            self.catalog
                .resolve(&self.agent)
                .and_then(|profile| profile.backend)
        });
        let in_place = holding && !self.external && backend.is_none();
        // One that restarts the session cannot take over a run in flight as
        // it stands: the run stops at its next step for it.
        let restarts_run = !in_place && self.is_busy();
        if !in_place && !restarts_run && self.rebuild_refused() {
            return false;
        }
        let change = CacheLoss::Connection {
            name: name.to_string(),
            retry: self.switch.retries(),
        };
        if self.hold_for_cache(change, name) {
            return false;
        }
        if restarts_run {
            self.defer_switch(RunSwitch::Connection(name.to_string()), true);
            return false;
        }
        connections.activate(&choice);
        // Whichever connection the run waited to restart on, this one wins.
        self.switch.take_deferred_connection();
        let in_run = in_place && self.runtime.is_busy();
        let left = self.connection.clone();
        self.provider = Arc::clone(&choice.provider);
        // Another endpoint names its models its own way.
        self.model_names.clear();
        self.provider_kind = choice.kind.clone();
        self.connection = choice.name.clone();
        // What a later settings edit is measured against.
        self.connection_settings = choice.settings.clone();
        self.switch.refreshed();
        // The connection's model replaces the one in use: another endpoint seldom
        // serves the same id.
        let model = ModelSpec {
            id: choice.model.clone(),
            context_window: choice.context_window,
            reasoning_budget: choice.settings.reasoning_budget(),
            thinking: choice.thinking.unwrap_or(self.model.thinking),
            ..self.model.clone()
        };
        self.configured_model = model.clone();
        if in_place {
            self.queue_model(model.clone(), in_run);
        } else {
            self.model = model.clone();
        }
        self.model_choices.clear();
        self.provider_backend = choice.backend.clone();
        // The meter stays the panel's: a reviewer still at work on the old
        // connection adds to the same totals.
        self.reviewer = ReviewerSetup {
            spent: self.reviewer.spent.clone(),
            ..choice.reviewer.clone()
        };
        self.side_models = choice.side_models.clone();
        self.backend = backend;
        if let Some(session) = &mut self.session {
            let written = session.append_connection_change(name).and_then(|_| {
                session.append_model_change(
                    &choice.kind,
                    &self.model.id,
                    Some(self.model.context_window),
                )
            });
            if let Err(error) = written {
                log::warn!("agent session write failed: {error}");
            }
        }
        let fresh = self.is_fresh();
        if in_place {
            self.reconnect_in_place(&choice, model, left, in_run);
        } else {
            self.rebuild_keeping_prompt();
        }
        // The silent window probe asks the new endpoint.
        self.context_probe = (!self.external).then(|| spawn_model_list(Arc::clone(&self.provider)));
        if in_run {
            self.notice(
                t.agent_notice_connection_next_step_fmt(name),
                NoticeKind::Info,
            );
        } else if !fresh {
            self.notice(t.agent_notice_connection_fmt(name), NoticeKind::Info);
        }
        true
    }

    /// The connection picker: each connection with its protocol and model,
    /// the one in use marked.
    pub(crate) fn connection_picker(&mut self) -> Vec<PanelEvent> {
        if self.connections.is_none() {
            return Vec::new();
        }
        // An external agent is restarted on any switch, which its tasks in
        // the background hold back: refused before the list rather than
        // after the pick. A run in flight is asked about after it instead.
        if self.external && !self.is_busy() && self.delegates_refuse_rebuild() {
            return vec![PanelEvent::NeedsRedraw];
        }
        let Some(connections) = &self.connections else {
            return Vec::new();
        };
        self.connection_choices = connections.list();
        let options = self
            .connection_choices
            .iter()
            .map(|entry| {
                let mark = current_mark(entry.name == self.connection);
                let model = if entry.model.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", entry.model)
                };
                format!(
                    "{mark}{} — {}{model}",
                    entry.name,
                    provider_label(&entry.kind)
                )
            })
            .collect();
        vec![PanelEvent::ShowSelect {
            title: termide_i18n::t().agent_pick_connection().to_string(),
            options,
            on_select: SelectAction::Custom(CONNECTION_ACTION.to_string()),
        }]
    }

    /// Ask when `switch` to `name`, which restarts the session, takes over
    /// the run in flight: at its next step, which pauses the run for the
    /// restart and carries it on there, or once it is over. For a run that
    /// has no step to stop at, the switch waits for its end unasked. A
    /// connection is not asked about: it is picked to leave the one in use,
    /// and takes over at the next step.
    fn ask_when_to_switch(&mut self, switch: RunSwitch, name: &str) {
        if !self.runtime.capabilities().stops_at_step {
            self.defer_switch(switch, false);
            return;
        }
        let t = termide_i18n::t();
        self.switch.ask_when(switch);
        let title = self.switch_title(name);
        self.pending_events.push(PanelEvent::ShowSelect {
            title,
            options: vec![
                t.agent_connection_next_step().to_string(),
                t.agent_connection_after_run().to_string(),
            ],
            on_select: SelectAction::Custom(CONNECTION_WHEN_ACTION.to_string()),
        });
    }

    /// The title of a card about switching to `name`: past the first
    /// request it says the prompt cache goes.
    fn switch_title(&self, name: &str) -> String {
        let t = termide_i18n::t();
        if self.is_fresh() {
            t.agent_connection_when_title_fmt(name)
        } else {
            t.agent_cache_loss_fmt(name)
        }
    }

    /// Hold `change` for the card asking about the prompt cache it loses;
    /// `false` when it goes ahead: no conversation yet, nothing cached, or
    /// not a pick of the user's ([`Self::pick`]).
    fn hold_for_cache(&mut self, change: CacheLoss, name: &str) -> bool {
        if !self.switch.asks_first() || self.is_fresh() {
            return false;
        }
        let t = termide_i18n::t();
        let title = self.switch_title(name);
        // The card says what switching costs: the conversation sent again
        // uncached, its size when known.
        let message = if let Some(tokens) = self.meter.known_context() {
            t.agent_cache_loss_resend_tokens_fmt(&format_tokens(tokens))
        } else {
            t.agent_cache_loss_resend().to_string()
        };
        self.pending_events.push(PanelEvent::ShowChoice {
            title,
            message,
            buttons: vec![
                t.agent_cache_loss_switch().to_string(),
                t.agent_cache_loss_cancel().to_string(),
            ],
            on_select: SelectAction::Custom(CACHE_LOSS_ACTION.to_string()),
        });
        self.switch.hold(change);
        true
    }

    /// Make a switch the user picked, asking first where it would lose the
    /// prompt cache.
    pub(crate) fn pick(&mut self, switch: impl FnOnce(&mut Self) -> bool) -> bool {
        self.switch.set_picking(true);
        let done = switch(self);
        self.switch.set_picking(false);
        done
    }

    /// The card asking about the cache answered: make the switch it held,
    /// or drop it.
    pub(crate) fn cache_loss_answered(&mut self, go: bool) {
        let Some(change) = self.switch.take_held() else {
            return;
        };
        if !go {
            return;
        }
        match change {
            CacheLoss::Model { id, window } => {
                self.switch_model(&id, window);
            }
            CacheLoss::AgentModel(id) => self.select_acp_model(&id),
            CacheLoss::Connection { name, retry } => self.connection_picked(&name, retry),
            CacheLoss::Agent(name) => {
                self.switch_agent(&name);
            }
        }
    }

    /// Connection `name` picked from the list: switch to it, and when the
    /// list was raised from a failure card (`retry`), try the request
    /// again there.
    pub(crate) fn connection_picked(&mut self, name: &str, retry: bool) {
        // Read by a hold for the cache, which keeps it for the answer.
        self.switch.set_retry(retry);
        let switched = self.switch_connection(name);
        self.switch.set_retry(false);
        if retry
            && switched
            && !self.switch.is_held()
            && matches!(self.pending, Some(Pending::Failure { .. }))
        {
            self.pending = None;
            self.retry_now();
        }
    }

    /// Make `switch` once the run in flight is over, or, `at_step`, at its
    /// next step boundary: the run pauses there, the switch restarts the
    /// session on the pause, which it keeps, and the run carries on on the
    /// new connection or agent. At once when the run is already over.
    pub(crate) fn defer_switch(&mut self, switch: RunSwitch, at_step: bool) {
        if !self.is_busy() {
            match switch {
                RunSwitch::Connection(name) => self.switch_connection(&name),
                RunSwitch::Agent(name) => self.switch_agent(&name),
            };
            return;
        }
        // A pause the user asked for already is theirs: the switch is made
        // on it, and the run waits for their `/continue` as it would.
        if at_step && !self.pause_requested && self.request_switch_stop() {
            self.switch.resume_run_after();
        }
        let at_step = at_step && self.pause_requested;
        let t = termide_i18n::t();
        let notice = match &switch {
            RunSwitch::Connection(name) => {
                if at_step {
                    t.agent_notice_connection_next_step_fmt(name)
                } else {
                    t.agent_notice_connection_after_run_fmt(name)
                }
            }
            RunSwitch::Agent(name) => {
                if at_step {
                    t.agent_notice_agent_next_step_fmt(name)
                } else {
                    t.agent_notice_agent_after_run_fmt(name)
                }
            }
        };
        self.switch.defer(switch);
        self.notice(notice, NoticeKind::Info);
    }

    /// A switch waiting for the run dropped by a pick back: the pause asked
    /// for it is withdrawn, and the run goes on where it is.
    fn drop_step_switch(&mut self) {
        if self.switch.drop_idle_pause() {
            if self.pause_requested {
                self.cancel_pause();
            } else if self.paused && !self.is_busy() {
                // Already at the pause, waiting for background tasks.
                self.resume();
            } else {
                self.runtime.cancel_pause();
            }
        }
    }

    /// Take the switches of connection and agent left for the run's end,
    /// once nothing is under way: the run, and a `/goal` or `/loop` judging
    /// it. A goal or loop carries on on the new connection and agent. Tasks
    /// still running in the background hold the switch until they finish, the
    /// run waiting at its pause meanwhile.
    pub(crate) fn apply_deferred_switches(&mut self) -> bool {
        let judging = self.loop_judging || self.goal_task.as_ref().is_some_and(|t| t.judging);
        if !self.switch.has_deferred() || self.is_busy() || judging {
            return false;
        }
        if !crate::live::background_of(self.panel_id).is_empty() {
            return self.switch.tell_wait() && self.delegates_refuse_rebuild();
        }
        let (goal, task) = (self.goal_task.take(), self.loop_task.take());
        // What was typed for the run and not taken yet goes on with it: the
        // restart drops the runtime that holds it.
        let texts = std::mem::take(&mut self.queued_texts);
        let queued = self.runtime.take_queued();
        let mut switched = false;
        if let Some(name) = self.switch.take_deferred_connection() {
            switched |= self.switch_connection(&name);
        }
        if let Some(name) = self.switch.take_deferred_agent() {
            switched |= self.switch_agent(&name);
        }
        if switched {
            // The new agent starts afresh: an early stop needs no restart.
            self.restart_due = false;
        }
        if self.goal_task.is_none() {
            self.goal_task = goal;
        }
        if self.loop_task.is_none() {
            self.loop_task = task;
        }
        // The pause asked for to make the switch at a step boundary is
        // over with it: the run carries on, on the new connection or agent,
        // or on the old one when the switch was refused. A run that ended
        // before reaching the pause has nothing to carry on.
        let resume = self.switch.take_resume_run() && self.paused;
        // The built-in loop reads its queue as it resumes; an external agent
        // is told to carry on first.
        if resume && self.external {
            self.resume();
        }
        if !queued.is_empty() {
            for message in queued {
                self.runtime.steer(message);
            }
            self.queued_texts = texts;
            self.set_queued(self.runtime.queue_lens());
        }
        if resume && !self.external {
            self.resume();
        }
        true
    }

    /// Whether the run stands at a pause taken only for a switch, which is
    /// still to be made: it carries on by itself once it is.
    pub(crate) fn waits_to_switch(&self) -> bool {
        self.paused && self.switch.has_deferred() && self.switch.resumes_run()
    }

    /// Move the built-in loop to `choice`'s endpoint without restarting
    /// it: during a run from its next step, the connection it runs on
    /// shown as left until then; otherwise at once.
    fn reconnect_in_place(
        &mut self,
        choice: &ConnectionChoice,
        model: ModelSpec,
        left: String,
        in_run: bool,
    ) {
        let reconnect = Reconnect {
            id: self.switch.next_reconnect(),
            provider: Arc::clone(&choice.provider),
            model,
            side_models: choice.side_models.clone(),
            reviewer: choice.reviewer.model.clone(),
        };
        if let Err(error) = self.runtime.reconnect(reconnect) {
            log::warn!("agent connection switch failed: {error}");
            return;
        }
        if in_run {
            self.switch.queue_connection(left, &self.connection);
        }
    }

    /// Take the current settings of the connection the panel runs on, so a
    /// connection edited in the settings reaches a panel already open. The
    /// conversation is kept: only who answers it, on what endpoint and with
    /// what window, follows the settings.
    ///
    /// A run going on keeps the endpoint it started on and the ask waits for
    /// the run's end; a connection that no longer exists leaves the panel on
    /// the one it has, as a reopen would find none either; and a panel
    /// watching another agent's task is left alone, its parent owning where
    /// it runs. Nothing is rebuilt when the connection did not move: no new
    /// runtime, no probe of the endpoint.
    pub(crate) fn refresh_connection(&mut self) -> bool {
        if self.is_delegate() {
            return false;
        }
        // Background tasks hold the runtime as a run does: the rebuild would
        // be refused after the panel took the new settings.
        if self.is_busy() || !crate::live::background_of(self.panel_id).is_empty() {
            self.switch.postpone_refresh();
            return false;
        }
        let name = self.connection.clone();
        let Some(choice) = self
            .connections
            .clone()
            .and_then(|connections| connections.build(&name, &self.agent))
        else {
            return false;
        };
        if choice.settings == self.connection_settings {
            return false;
        }
        // The model and its window follow the connection only when the
        // connection's own settings moved them: a panel that picked a model of
        // the endpoint by hand keeps it across an unrelated edit.
        let model = ModelSpec {
            id: choice.model.clone(),
            context_window: choice.context_window,
            ..self.model.clone()
        };
        let changed_model =
            model.id != self.model.id || model.context_window != self.model.context_window;
        self.connection_settings = choice.settings.clone();
        self.switch.refreshed();
        if let Some(connections) = self.connections.as_ref() {
            connections.activate(&choice);
        }
        self.provider = Arc::clone(&choice.provider);
        // Another endpoint names its models its own way.
        self.model_names.clear();
        self.provider_kind = choice.kind.clone();
        self.provider_backend = choice.backend.clone();
        // The meter stays the panel's, as on a switch.
        self.reviewer = ReviewerSetup {
            spent: self.reviewer.spent.clone(),
            ..choice.reviewer.clone()
        };
        self.side_models = choice.side_models.clone();
        if changed_model {
            self.configured_model = model.clone();
            self.model = model;
            self.model_choices.clear();
        }
        // The reasoning budget is the connection's, whatever model it runs.
        let budget = choice.settings.reasoning_budget();
        self.model.reasoning_budget = budget;
        self.configured_model.reasoning_budget = budget;
        self.backend = self.provider_backend.clone().or_else(|| {
            self.catalog
                .resolve(&self.agent)
                .and_then(|profile| profile.backend)
        });
        if changed_model {
            if let Some(session) = &mut self.session {
                if let Err(error) = session.append_model_change(
                    &choice.kind,
                    &self.model.id,
                    Some(self.model.context_window),
                ) {
                    log::warn!("agent session write failed: {error}");
                }
            }
        }
        self.rebuild_keeping_prompt();
        // The silent window probe asks the endpoint the settings now name.
        self.context_probe = (!self.external).then(|| spawn_model_list(Arc::clone(&self.provider)));
        true
    }

    /// Continue the session on another model of the same endpoint. The
    /// context window follows the endpoint's figure when it gave one and
    /// stays as configured otherwise; the token limit is always the
    /// configured one. During a run it applies from the run's next step.
    pub(crate) fn switch_model(&mut self, id: &str, context_window: Option<u64>) -> bool {
        let id = id.trim();
        if id.is_empty() {
            return false;
        }
        let new_window = context_window.unwrap_or(self.model.context_window);
        let id_changed = id != self.model.id;
        // Re-selecting the same model still adopts a newly-known context window
        // (a provider's `max_model_len`); nothing to do only when both match.
        if !id_changed && new_window == self.model.context_window {
            return true;
        }
        let change = CacheLoss::Model {
            id: id.to_string(),
            window: context_window,
        };
        if id_changed && self.hold_for_cache(change, id) {
            return false;
        }
        let model = ModelSpec {
            id: id.to_string(),
            context_window: new_window,
            ..self.model.clone()
        };
        // During a run the switch applies from its next step.
        let in_run = self.runtime.is_busy();
        if let Err(error) = self.runtime.set_model(model.clone()) {
            self.notice(
                termide_i18n::t()
                    .agent_notice_cannot_switch_model_fmt(&Self::prompt_error_text(error)),
                NoticeKind::Warn,
            );
            return false;
        }
        self.queue_model(model, in_run);
        if let Some(session) = &mut self.session {
            if let Err(error) = session.append_model_change(
                self.provider_kind.as_str(),
                id,
                Some(self.model.context_window),
            ) {
                log::warn!("agent session write failed: {error}");
            }
        }
        // A silent window adoption (same id) leaves no notice; nor does a fresh
        // session, where the banner shows the new model instead.
        if id_changed && !self.is_fresh() {
            let t = termide_i18n::t();
            let text = if self.switch.running_model().is_some() {
                t.agent_notice_model_next_step_fmt(id)
            } else {
                t.agent_notice_model_fmt(id)
            };
            self.notice(text, NoticeKind::Info);
        }
        // Another model has no cache of this prompt: what is refused can
        // leave the context for free.
        if id_changed && self.toolset.context_lags() {
            self.refresh_context();
        }
        true
    }

    /// Adopt what a `list_models` result says: with the model left to the
    /// provider, its first model — for this session and the next ones the
    /// panel starts; otherwise the active model's real context window, when
    /// it is known and differs. Returns whether anything changed.
    pub(crate) fn adopt_listed_models(&mut self, models: &[ModelInfo]) -> bool {
        if self.is_busy() {
            return false;
        }
        if self.model.id.is_empty() {
            let Some(first) = models.first() else {
                return false;
            };
            let adopted = self.switch_model(&first.id, first.context_window);
            if adopted && self.configured_model.id.is_empty() {
                self.configured_model.id = self.model.id.clone();
                self.configured_model.context_window = self.model.context_window;
            }
            return adopted;
        }
        let Some(window) = models
            .iter()
            .find(|m| m.id == self.model.id)
            .and_then(|m| m.context_window)
        else {
            return false;
        };
        if window == self.model.context_window {
            return false;
        }
        let id = self.model.id.clone();
        self.switch_model(&id, Some(window))
    }

    /// The reasoning levels the model offers, lowest first; empty when it
    /// cannot be asked (an external agent, a server that decides alone).
    pub(crate) fn thinking_levels(&self) -> Vec<ThinkingLevel> {
        if self.external {
            return Vec::new();
        }
        self.provider.thinking_levels(&self.model.id)
    }

    /// The level the model actually gets: the one asked for, or the
    /// nearest it has.
    pub(crate) fn effective_thinking(&self, levels: &[ThinkingLevel]) -> ThinkingLevel {
        self.model.thinking.nearest(levels)
    }

    /// How a level reads in the status bar and the picker: an on/off model
    /// shows the switch, a graded one the level's name.
    pub(crate) fn thinking_label(level: ThinkingLevel, levels: &[ThinkingLevel]) -> String {
        let t = termide_i18n::t();
        if is_switch(levels) {
            if level == ThinkingLevel::Off {
                t.agent_chip_off()
            } else {
                t.agent_chip_on()
            }
            .to_string()
        } else {
            level.label().to_string()
        }
    }

    /// The chip's action: an on/off model flips, a graded one opens the
    /// level picker.
    pub(crate) fn reasoning_action(&mut self) -> Vec<PanelEvent> {
        if let Some(option) = self.acp_thought_option().cloned() {
            return self.acp_option_picker(option);
        }
        let levels = self.thinking_levels();
        if levels.is_empty() {
            return Vec::new();
        }
        let current = self.effective_thinking(&levels);
        if is_switch(&levels) {
            let next = levels.into_iter().find(|level| *level != current);
            if let Some(level) = next {
                self.set_thinking(level);
            }
            return vec![PanelEvent::NeedsRedraw];
        }
        let options = levels
            .iter()
            .map(|level| format!("{}{}", current_mark(*level == current), level.label()))
            .collect();
        vec![PanelEvent::ShowSelect {
            title: termide_i18n::t().agent_change_reasoning().to_string(),
            options,
            on_select: SelectAction::Custom(REASONING_ACTION.to_string()),
        }]
    }

    /// Ask the model for `level` of reasoning. Applies to the next request —
    /// the next step of a run in flight — and is remembered in the session log so a resume comes back with the
    /// same choice.
    pub(crate) fn set_thinking(&mut self, level: ThinkingLevel) -> bool {
        if self.external {
            return false;
        }
        let mut model = self.model.clone();
        model.thinking = level;
        // During a run the level applies from its next step.
        let in_run = self.runtime.is_busy();
        if let Err(error) = self.runtime.set_model(model.clone()) {
            self.notice(
                termide_i18n::t()
                    .agent_notice_cannot_change_reasoning_fmt(&Self::prompt_error_text(error)),
                NoticeKind::Warn,
            );
            return false;
        }
        self.queue_model(model, in_run);
        if let Some(session) = &mut self.session {
            if let Err(error) = session.append_thinking_change(level) {
                log::warn!("agent session write failed: {error}");
            }
        }
        let levels = self.thinking_levels();
        let label = Self::thinking_label(self.effective_thinking(&levels), &levels);
        let t = termide_i18n::t();
        let text = if self.switch.running_model().is_some() {
            t.agent_notice_reasoning_next_step_fmt(&label)
        } else {
            t.agent_notice_reasoning_fmt(&label)
        };
        self.notice(text, NoticeKind::Info);
        true
    }

    /// Make `model` the one the session goes on with. Picked during a run
    /// (`in_run`), it waits for the run's next step: the model the run is on
    /// is kept for the chips until the run takes the new one up, and a pick
    /// back to it leaves nothing waiting.
    fn queue_model(&mut self, model: ModelSpec, in_run: bool) {
        if in_run {
            self.switch.queue_model(&self.model, &model);
        }
        self.model = model;
    }
}

/// Whether `levels` is an on/off switch rather than a scale.
fn is_switch(levels: &[ThinkingLevel]) -> bool {
    levels.len() == 2 && levels[0] == ThinkingLevel::Off
}
