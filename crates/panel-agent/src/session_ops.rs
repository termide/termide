//! Session operations: switching, renaming and resuming sessions, deleting
//! one, its summary, undo, and the `/handoff` brief.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::runtime::local_minute;
use termide_agent_core::{
    ContextLoad, EntryKind, LockExt, PromptError, Session, SessionSummary, UserMessage,
    FIRST_PROMPT_CHARS,
};
use termide_core::{ConfirmAction, InputAction, PanelEvent};
use termide_ui::ChoiceForm;

use crate::acp_choices::AcpChoices;
use crate::pending::Pending;
use crate::runtime::{
    acp_choices, checkpoint_store, preferred_acp_model, session_agent, session_model,
    spawn_runtime, start_session, SpawnRequest, Spawned,
};
use crate::toolset::served_skills;
use crate::toolset_state::OfferedLists;
use crate::unfinished::Restored;
use crate::{
    format_tokens, shorten_path, single_line, transcript, truncate_title, AgentPanel, Item,
    NoticeKind, COMPACT_COMMAND, DELETE_RECENT_ACTION, DELETE_SESSION_ACTION, FORK_COMMANDS_GRACE,
    FORK_SESSION_ACTION, RENAME_RECENT_ACTION,
};

/// The pause a rebuild on the same session carries over to the new agent.
struct CarriedPause {
    /// How a pause taken up from the log was to go on, if it was one.
    restored: Option<Restored>,
    /// When the pause began, while its line ticks.
    since: Option<std::time::Instant>,
    /// The paused run's start, so its clock goes on from the request.
    run_start: Option<std::time::Instant>,
}

/// Delete a session the panel is leaving when it holds no conversation, so
/// empty sessions do not clutter the list or the disk. A session with any
/// message or a user-given name is kept.
pub(crate) fn discard_if_empty(session: Session) {
    if session.is_empty() {
        discard(session);
    }
}

/// Delete `session` from disk unconditionally (the `/clear` path). A failure is
/// logged rather than surfaced: the session is being abandoned regardless.
pub(crate) fn discard(session: Session) {
    if let Err(error) = session.discard() {
        log::warn!("could not remove agent session: {error}");
    }
}

impl AgentPanel {
    /// Replace the running agent with one continuing `session` (or a fresh
    /// one when `None`). Refuses while a run is in flight.
    ///
    /// A failed request belongs to the conversation, not to the agent or the
    /// endpoint that failed on it: [`Self::rebuild_keeping_prompt`] keeps its
    /// card and its wait across the rebuild, so one can pick another
    /// connection or agent from the status strip and answer the card with
    /// "Try again now" — which is how a subscription limit is got past. Here,
    /// where the conversation itself may change, they are given up: the
    /// request stays with the log it failed on.
    pub fn switch_session(&mut self, session: Option<Session>) -> bool {
        if self.rebuild_refused() {
            return false;
        }
        // A caller rebuilding on the same session has taken it out and hands
        // it back; one after a new session may have dropped the old already.
        let leaves = match (&session, &self.session) {
            (None, _) => true,
            (Some(next), Some(old)) => next.id() != old.id(),
            (Some(_), None) => false,
        };
        if leaves {
            self.drop_user_commands();
        }
        // A search in the banner's list ends with the banner it searched,
        // and the prompt box gets its own text back.
        self.end_session_search();
        // What the session being left has going is written before it goes,
        // what its reviewer spent last included.
        self.sync_autorun();
        self.take_reviewer_spent();
        // A new session starts with the tools the one left had switched off,
        // as it keeps the permissions; a resumed one has its own set.
        let inherited = if session.is_none() {
            self.toolset.off().clone()
        } else {
            BTreeSet::new()
        };
        let session = session.or_else(|| {
            let mut session = start_session(
                self.session_dir.as_deref(),
                &self.cwd,
                &self.connection,
                &self.provider_kind,
                &self.model,
                &self.agent,
            )?;
            // Written to its log, so a reopen comes back with it.
            if !inherited.is_empty() {
                let disabled: Vec<String> = inherited.iter().cloned().collect();
                if let Err(error) = session.append_toolset(&disabled) {
                    log::warn!("agent session write failed: {error}");
                }
            }
            Some(session)
        });
        let model = session_model(&self.configured_model, session.as_ref());
        self.checkpoints = checkpoint_store(self.session_dir.as_deref(), session.as_ref());
        let (mut agent, mut system_prompt, mut tools) = (
            self.agent.clone(),
            self.system_prompt.clone(),
            self.tools.clone(),
        );
        let (toolset_off, resolved) = session_agent(
            self.catalog.as_ref(),
            &agent,
            self.toolset.built_without(),
            &inherited,
            session.as_ref(),
        );
        // The model the agent's definition names, which an external agent is
        // asked for.
        let mut agent_model = None;
        let rebuilt = resolved.is_some();
        if let Some((name, profile)) = resolved {
            agent_model = profile.model.clone();
            agent = name;
            system_prompt = profile.system_prompt;
            tools = profile.tools;
            self.backend = self.provider_backend.clone().or(profile.backend);
            let offer = OfferedLists {
                tools: profile.offered,
                skills: profile.skills,
            };
            self.toolset.take_profile(offer, profile.late_tools);
            if let Some(mode) = profile.mode {
                self.rules.mode = mode;
            }
        }
        // The mode the session last ran in outlives a reopen, over the
        // agent's and the configured one.
        if let Some(mode) = session.as_ref().and_then(Session::current_mode) {
            self.rules.mode = mode;
        }
        // The mode a plan returns to: the session's, else the one worked in
        // so far.
        if let Some(mode) = session.as_ref().and_then(Session::working_mode) {
            self.working_mode = mode;
        }
        self.toolset.enter_session(toolset_off, rebuilt);
        let Spawned {
            runtime,
            permission_rx,
            question_rx,
            suggestion_rx,
            transcript,
            mode,
            external,
            handed,
        } = spawn_runtime(
            &self.runtime_config,
            SpawnRequest {
                provider: &self.provider,
                tools: &tools,
                model: &model,
                cwd: &self.cwd,
                system_prompt: &system_prompt,
                rules: self.effective_rules(),
                reviewer: &self.reviewer,
                side_models: &self.side_models,
                backend: self.backend.as_ref(),
                checkpoints: self.checkpoints.clone(),
                fold: self.fold,
                session: session.as_ref(),
                blocked: self.toolset.blocked(),
                skills: served_skills(self.catalog.as_ref(), &self.toolset),
                panel: self.panel_id,
                fork: None,
            },
        );
        // Dropping the old runtime cancels it and asks its worker to stop.
        self.runtime = runtime;
        self.external = external;
        self.permission_rx = permission_rx;
        self.question_rx = question_rx;
        self.handed = handed;
        self.suggestion_rx = suggestion_rx;
        self.pending = None;
        self.close_find();
        self.keep_line = None;
        self.transcript = transcript;
        self.mcp.runtime_replaced();
        // Leaving the current session: if it was never used, delete it so an
        // empty session does not clutter the list or the disk. On a
        // same-session rebuild (switch agent, undo) the caller has already
        // taken the session out, so there is nothing to leave here.
        if let Some(old) = self.session.take() {
            if session.as_ref().map(Session::id) != Some(old.id()) {
                self.release_terminals(&old);
            }
            discard_if_empty(old);
            // The unfinished delegates and the answer owed to a delegating
            // panel were the session left's, not the next one's.
            self.restored_delegates.clear();
            self.delegates_unasked = false;
            self.carry_back = None;
            self.held_reports.clear();
        }
        self.session = session;
        self.model = model;
        self.switch.run_over();
        self.agent = agent;
        self.system_prompt = system_prompt;
        self.tools = tools;
        self.catalog.set_mode(mode.get());
        self.mode = mode;
        self.model_choices.clear();
        self.model_fetch = None;
        self.clear_input();
        self.history_pos = None;
        self.draft.clear();
        self.completion = None;
        self.top = 0;
        self.follow = true;
        self.queued = (0, 0);
        self.queued_texts.clear();
        // So does a failed request: its retry would go to this runtime now,
        // on a conversation that never made it.
        if let Some(Pending::Failure { .. }) = &self.pending {
            self.pending = None;
        }
        self.retry_wait = None;
        self.retry_attempts = 0;
        self.retry_ready = false;
        // A paused run belonged to the runtime just dropped: the pause and the
        // loop or goal it was part of end here, unless a rebuild on the same
        // session carries them over ([`Self::rebuild_keeping_prompt`]).
        self.paused = false;
        self.run_paused = false;
        self.pause_start = None;
        self.resuming = false;
        self.run_start = None;
        // An external agent may have streamed past its turn's end, leaving a
        // live clock no `AgentEnd` will clear: it must not tick under the new
        // session's banner.
        self.activity = None;
        self.loop_task = None;
        // A judge call in flight went with the old runtime: its verdict
        // never comes, and the flag would hold back every later judge.
        self.loop_judging = false;
        self.goal_task = None;
        self.restored = None;
        self.adopt_logged_autorun();
        self.run_start_due = false;
        self.pause_requested = false;
        self.stop_requested = None;
        // The totals and the context's fill are the session's: what its log
        // says it spent so far and how full it last stood.
        self.seed_meter();
        self.seed_checklist();
        // What the previous agent stated is not this one's.
        self.acp = AcpChoices::new(acp_choices(
            self.external,
            agent_model.or_else(|| preferred_acp_model(&self.model)),
            &self.connection_settings.reasoning,
            self.session.as_ref(),
        ));
        self.refresh_recent_sessions();
        true
    }

    /// Whether the runtime cannot be rebuilt now, told in a notice: a run is
    /// in flight, or tasks handed over in the background still ask through
    /// this session's channels and answer into it — they finish first, as a
    /// run does. A switch asks before it changes anything, so a refusal
    /// leaves the panel whole on what it had.
    pub(crate) fn rebuild_refused(&mut self) -> bool {
        if self.is_busy() {
            self.notice(termide_i18n::t().agent_notice_busy(), NoticeKind::Warn);
            return true;
        }
        self.delegates_refuse_rebuild()
    }

    /// Whether tasks handed over in the background hold back a rebuild,
    /// saying so in a notice; their sessions run on the runtime it ends.
    pub(crate) fn delegates_refuse_rebuild(&mut self) -> bool {
        let delegates = crate::live::background_of(self.panel_id).len();
        if delegates > 0 {
            self.notice(
                termide_i18n::t().agent_notice_delegates_running_fmt(delegates),
                NoticeKind::Warn,
            );
            return true;
        }
        false
    }

    /// Rebuild the agent on the session it runs — after a connection or
    /// agent switch — keeping what is typed in the prompt box, its large
    /// pastes and its cursor: the switch changes who answers, not the request.
    pub(crate) fn rebuild_keeping_prompt(&mut self) -> bool {
        self.end_session_search();
        // What the failed request holds is kept over this rebuild: the switch
        // changes who answers, not what was asked. See [`Self::switch_session`].
        let waiting = self.holds_failed_request();
        let held = self.pending.take();
        let (wait, attempts, ready) = (self.retry_wait, self.retry_attempts, self.retry_ready);
        // The question about work left unfinished is the session's too.
        let asked = matches!(
            held,
            Some(Pending::Unfinished { .. } | Pending::PickDelegates { .. })
        );
        // A paused run moves to the new agent where it stands, as a reopen
        // takes it up from the log: `/continue` carries it on there.
        let pause = self.paused.then_some(CarriedPause {
            restored: self.restored,
            since: self.pause_start,
            run_start: self.run_start,
        });
        let (goal, task) = if waiting || pause.is_some() {
            (self.goal_task.take(), self.loop_task.take())
        } else {
            (None, None)
        };
        let rebuilt = self.switch_keeping_prompt();
        if rebuilt && (waiting || asked) {
            self.pending = held;
        }
        if rebuilt && (waiting || pause.is_some()) {
            self.goal_task = goal;
            self.loop_task = task;
        }
        if let Some(pause) = pause.filter(|_| rebuilt) {
            self.carry_pause(pause);
        }
        if rebuilt {
            self.retry_wait = wait;
            self.retry_attempts = attempts;
            self.retry_ready = ready;
        }
        rebuilt
    }

    /// Start the external agent anew on the session it runs, after it died
    /// or was stopped before its first reply: the prompt box stays (see
    /// [`Self::switch_keeping_prompt`]), and so do the notices that ended
    /// the transcript, which the log it is rebuilt from does not hold — why
    /// the agent restarts, and where the messages it left waiting went.
    pub(crate) fn restart_on_session(&mut self) -> bool {
        let items = self.transcript.items();
        let notices = items
            .iter()
            .rev()
            .take_while(|item| matches!(item, Item::Notice { .. }))
            .count();
        let notices = items[items.len() - notices..].to_vec();
        let restarted = self.switch_keeping_prompt();
        for notice in notices {
            self.transcript.push(notice);
        }
        restarted
    }

    /// Start the agent anew on the session it runs, keeping what is typed
    /// in the prompt box, its large pastes and its cursor: the new agent
    /// changes who answers, not the request, and the messages a dead agent
    /// left waiting were put back there ([`Self::return_queued`]).
    fn switch_keeping_prompt(&mut self) -> bool {
        let prompt = self.input.multiline(0).cloned();
        let pastes = std::mem::take(&mut self.pastes);
        let paste_seq = self.paste_seq;
        let session = self.session.take();
        let restarted = self.switch_session(session);
        if let (Some(prompt), Some(area)) = (prompt, self.input.multiline_mut(0)) {
            *area = prompt;
        }
        self.pastes = pastes;
        self.paste_seq = paste_seq;
        restarted
    }

    /// Take up on the rebuilt agent the pause the dropped one stood at: its
    /// line back at the transcript's end — ticking on from when it began if
    /// it was ticking —, and `/continue` resuming the run on the built-in
    /// loop or telling an external agent to carry on.
    fn carry_pause(&mut self, pause: CarriedPause) {
        let restored = match pause.restored {
            Some(Restored::Autorun) => Restored::Autorun,
            _ if self.runtime.capabilities().can_pause => Restored::Resume,
            _ => Restored::Prompt,
        };
        if pause.since.is_some() {
            self.transcript.end_run(0, "", true, true);
            self.pause_start = pause.since;
            self.run_paused = true;
        } else if let Some(mark) = self.session.as_ref().and_then(Session::unfinished_run) {
            self.mark_run_end(mark);
        }
        self.run_start = pause.run_start;
        self.paused = true;
        self.restored = Some(restored);
    }

    /// Re-read the sessions the welcome banner offers, the cursor back on the
    /// newest: while the session is fresh, this directory's others that hold
    /// a conversation (or a name) and no panel has open, newest first;
    /// nothing once there is a conversation to show instead. They are read
    /// on a worker and land on a later tick.
    pub(crate) fn refresh_recent_sessions(&mut self) {
        self.recent.select(0);
        self.banner_top = 0;
        self.load_recent_sessions(None);
    }

    /// Re-read the banner's sessions once another panel opened or released
    /// one, so an open session leaves the list and a released one comes
    /// back; the cursor stays on the session it was on while that is listed.
    /// A cheap check while nothing changed, for the tick.
    pub(crate) fn follow_open_sessions(&mut self) -> bool {
        if !self.banner_shown() || !self.recent.outdated() {
            return false;
        }
        let selected = self.recent.current().map(|summary| summary.path.clone());
        self.load_recent_sessions(selected);
        false
    }

    /// Whether the welcome banner is up and lists recent sessions, so `Tab`
    /// can take the keyboard into that list.
    pub(crate) fn recent_list_shown(&self) -> bool {
        self.banner_shown() && !self.recent.shown().is_empty()
    }

    /// The banner's last first row on screen, by the last render's layout.
    pub(crate) fn banner_max_top(&self) -> usize {
        self.banner_rows.saturating_sub(self.viewport_height())
    }

    /// Move the banner list's cursor by `delta` rows, clamped to the list,
    /// and scroll it into view.
    pub(crate) fn move_recent_selection(&mut self, delta: isize) {
        self.recent.move_by(delta);
        self.scroll_recent_selection_into_view();
    }

    /// Bring the banner list's cursor on screen, scrolling as little as
    /// possible, by the last render's layout. On the first session the
    /// banner scrolls back to its top when that leaves the cursor in view,
    /// so walking up the list brings the fields back.
    pub(crate) fn scroll_recent_selection_into_view(&mut self) {
        let view = self.viewport_height();
        if view == 0 {
            return;
        }
        let row = self.recent.cursor_row();
        if self.recent.selected() == 0 && row < view {
            self.banner_top = 0;
        } else if row < self.banner_top {
            self.banner_top = row;
        } else if row >= self.banner_top + view {
            self.banner_top = row + 1 - view;
        }
    }

    /// Sessions of this project, newest first.
    #[cfg(test)]
    #[must_use]
    pub fn session_list(&self) -> Vec<SessionSummary> {
        self.session_dir
            .as_ref()
            .and_then(|dir| Session::list(dir).ok())
            .unwrap_or_default()
    }

    /// Start a `/handoff`: a read-only model call that distils the unfinished
    /// work into a brief; the verdict arrives as an `AgentEvent::Handoff`.
    pub(crate) fn start_handoff(&mut self) -> Vec<PanelEvent> {
        match self.runtime.handoff() {
            Ok(()) => self.notice(
                termide_i18n::t().agent_notice_handoff_preparing(),
                NoticeKind::Info,
            ),
            Err(PromptError::Busy) => {
                self.notice(termide_i18n::t().agent_notice_busy(), NoticeKind::Warn)
            }
            Err(error) => self.notice(
                termide_i18n::t().agent_notice_cannot_handoff_fmt(&Self::prompt_error_text(error)),
                NoticeKind::Warn,
            ),
        }
        vec![PanelEvent::NeedsRedraw]
    }

    /// Write the handoff brief to `HANDOFF.md` in the panel's working directory,
    /// where a fresh session or another agent (including an external one that
    /// reads files) can pick it up.
    pub(crate) fn save_handoff(&mut self, brief: &str) {
        let path = self.cwd.join("HANDOFF.md");
        match std::fs::write(&path, brief) {
            Ok(()) => {
                self.notice(
                    termide_i18n::t().agent_notice_handoff_written_fmt(&path.display().to_string()),
                    NoticeKind::Info,
                );
                self.pending_events
                    .push(PanelEvent::FileChangedOnDisk(path));
            }
            Err(error) => self.notice(
                termide_i18n::t().agent_notice_cannot_write_handoff_fmt(&error.to_string()),
                NoticeKind::Warn,
            ),
        }
    }

    /// Discard the current session and start a fresh one seeded with the
    /// handoff brief as its first request, so work continues from it.
    pub(crate) fn handoff_to_new_session(&mut self, brief: String) -> Vec<PanelEvent> {
        if let Some(old) = self.session.take() {
            discard(old);
        }
        self.switch_session(None);
        self.send(format!(
            "{}\n\n{brief}",
            termide_agent_core::handoff::CONTINUATION_LEAD
        ))
    }

    /// The first request on one line, which titles a conversation with no
    /// name; `None` before there is one.
    pub(crate) fn first_request(&self) -> Option<String> {
        self.transcript.items().iter().find_map(|item| match item {
            Item::User { text, command, .. } => Some(single_line(command.as_ref().unwrap_or(text))),
            // A task another agent gave this panel names it too.
            _ => transcript::peer_message_subject(item).map(|s| single_line(&s)),
        })
    }

    /// What the rename prompt starts from: the name, else the first request
    /// that stands in for it in the title, a large pasted one cut to what a
    /// session summary keeps.
    pub(crate) fn name_to_edit(&self) -> String {
        match self.session.as_ref().and_then(Session::name) {
            Some(name) => name.to_string(),
            None => self
                .first_request()
                .unwrap_or_default()
                .chars()
                .take(FIRST_PROMPT_CHARS)
                .collect(),
        }
    }

    /// Name the conversation, so the panel title shows it instead of the
    /// first prompt. `false` when there is no session log to record it in.
    pub fn rename_session(&mut self, name: &str) -> bool {
        let Some(session) = &mut self.session else {
            return false;
        };
        match session.set_name(name) {
            Ok(_) => true,
            Err(error) => {
                log::warn!("cannot rename the agent conversation: {error}");
                false
            }
        }
    }

    /// Open the session the picker offered at `index`.
    pub(crate) fn resume_choice(&mut self, index: usize) -> bool {
        let Some(summary) = self.resume.pick(index) else {
            return false;
        };
        self.open_session(&summary)
    }

    /// Open the recent session the welcome banner offered at `index`. The
    /// keyboard goes back to the prompt, so the conversation continues there.
    pub(crate) fn open_recent_session(&mut self, index: usize) -> bool {
        let Some(summary) = self.recent.shown().get(index).cloned() else {
            return false;
        };
        self.chat_focus = false;
        self.open_session(&summary)
    }

    /// Switch to the session `summary` lists, unless it is already open. A
    /// session another panel holds, or one gone from disk, is refused with a
    /// notice.
    fn open_session(&mut self, summary: &SessionSummary) -> bool {
        if self.session.as_ref().map(Session::path) == Some(summary.path.as_path()) {
            return true; // already open
        }
        match Session::open_exclusive(&summary.path) {
            Ok(session) => {
                // Work the session was left with is offered to carry on.
                if self.switch_session(Some(session)) {
                    self.restore_unfinished();
                }
            }
            Err(error) => {
                log::warn!("cannot open {}: {error}", summary.path.display());
                self.notice(
                    termide_i18n::t().agent_notice_cannot_open_session_fmt(&error.to_string()),
                    NoticeKind::Error,
                );
            }
        }
        true
    }

    /// Offer to undo the last request: its files go back and the
    /// conversation is rewound to before it.
    pub(crate) fn ask_undo(&mut self) -> Vec<PanelEvent> {
        if self.is_busy() {
            self.notice(termide_i18n::t().agent_notice_busy(), NoticeKind::Warn);
            return vec![PanelEvent::NeedsRedraw];
        }
        let files = self
            .checkpoints
            .as_ref()
            .map(|store| store.lock_ok().last_files())
            .unwrap_or_default();
        if files.is_empty() {
            self.notice(
                termide_i18n::t().agent_notice_nothing_to_undo(),
                NoticeKind::Info,
            );
            return vec![PanelEvent::NeedsRedraw];
        }
        let names: Vec<String> = files
            .iter()
            .map(|path| {
                path.strip_prefix(&self.cwd)
                    .unwrap_or(path)
                    .display()
                    .to_string()
            })
            .collect();
        let t = termide_i18n::t();
        let changed = if names.len() == 1 {
            names[0].clone()
        } else {
            t.agent_undo_changed_files_fmt(names.len(), &names.join(", "))
        };
        let form = ChoiceForm::new(
            t.agent_undo_confirm_fmt(&changed),
            vec![t.agent_undo_restore().to_string()],
        )
        .with_cancel(t.agent_undo_keep());
        self.pending = Some(Pending::Undo { form });
        vec![PanelEvent::NeedsRedraw]
    }

    /// Offer to delete the current session (F8, or the panel's `[≡]` menu):
    /// a confirmation modal, since it removes the log for good. The accepted
    /// answer comes back as `PanelCommand::Confirmed(DELETE_SESSION_ACTION)`.
    pub(crate) fn ask_delete_session(&mut self) -> Vec<PanelEvent> {
        if self.is_busy() {
            self.notice(termide_i18n::t().agent_notice_busy(), NoticeKind::Warn);
            return vec![PanelEvent::NeedsRedraw];
        }
        let t = termide_i18n::t();
        let name = self
            .session
            .as_ref()
            .and_then(Session::name)
            .map(str::to_string);
        let id = self
            .session
            .as_ref()
            .map(Session::path)
            .and_then(Path::file_stem)
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let label = name
            .clone()
            .unwrap_or_else(|| t.agent_delete_this_session().to_string());
        let confirm = t.agent_delete_confirm_fmt(&label);
        // The log's id under the question, after the name when it has one.
        let message = match (name, id.is_empty()) {
            (_, true) => confirm,
            (Some(name), false) => format!("{confirm}\n{name} · {id}"),
            (None, false) => format!("{confirm}\n{id}"),
        };
        vec![PanelEvent::ShowConfirm {
            message,
            on_confirm: ConfirmAction::Custom(DELETE_SESSION_ACTION.to_string()),
        }]
    }

    /// Ask to delete the recent session under the banner list's cursor (F8 or
    /// Delete while the list has the keyboard); the answer comes back as
    /// `PanelCommand::Confirmed(DELETE_RECENT_ACTION)`.
    pub(crate) fn ask_delete_recent_session(&mut self) -> Vec<PanelEvent> {
        let Some(summary) = self.recent.ask_delete() else {
            return vec![];
        };
        let confirm = termide_i18n::t().agent_delete_confirm_fmt(&truncate_title(&summary.label()));
        let id = summary
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let message = format!("{confirm}\n{} · {id}", local_minute(summary.modified));
        vec![PanelEvent::ShowConfirm {
            message,
            on_confirm: ConfirmAction::Custom(DELETE_RECENT_ACTION.to_string()),
        }]
    }

    /// Delete the recent session the confirmation was asked for. It is
    /// claimed first, so one another panel opened meanwhile is left alone;
    /// the cursor stays on the row it was on.
    pub(crate) fn perform_delete_recent_session(&mut self) -> Vec<PanelEvent> {
        let Some(path) = self.recent.take_to_delete() else {
            return vec![];
        };
        let result = Session::open_exclusive(&path).and_then(Session::discard);
        // The cursor stays on its row once the list is read again.
        self.load_recent_sessions(None);
        match result {
            Ok(()) => vec![PanelEvent::NeedsRedraw],
            Err(error) => {
                log::warn!("cannot delete {}: {error}", path.display());
                vec![
                    PanelEvent::SetStatusMessage {
                        message: error.to_string(),
                        is_error: true,
                    },
                    PanelEvent::NeedsRedraw,
                ]
            }
        }
    }

    /// Ask for a new name for the recent session under the banner list's
    /// cursor (F2 while the list has the keyboard), starting from the title the
    /// list shows; the answer comes back as
    /// `PanelCommand::InputSubmitted(RENAME_RECENT_ACTION)`.
    pub(crate) fn ask_rename_recent_session(&mut self) -> Vec<PanelEvent> {
        let Some(summary) = self.recent.ask_rename() else {
            return vec![];
        };
        vec![PanelEvent::ShowInput {
            prompt: termide_i18n::t().agent_rename_prompt().to_string(),
            initial_value: summary.title().unwrap_or_default(),
            on_submit: InputAction::Custom(RENAME_RECENT_ACTION.to_string()),
        }]
    }

    /// Rename the recent session the prompt was opened for. It is claimed
    /// first, so one another panel opened meanwhile is left alone. The rename
    /// is a new entry, so the session may move up the list; the cursor follows
    /// it.
    pub(crate) fn perform_rename_recent_session(&mut self, name: &str) -> Vec<PanelEvent> {
        let Some(path) = self.recent.take_to_rename() else {
            return vec![];
        };
        // A session with no messages is listed only for its name: cleared, it
        // is an untouched one, discarded as such rather than left unlisted.
        let result = Session::open_exclusive(&path).and_then(|mut session| {
            session.set_name(name)?;
            if session.is_empty() {
                session.discard()?;
            }
            Ok(())
        });
        self.load_recent_sessions(Some(path.clone()));
        match result {
            Ok(_) => vec![PanelEvent::NeedsRedraw],
            Err(error) => {
                log::warn!("cannot rename {}: {error}", path.display());
                vec![
                    PanelEvent::SetStatusMessage {
                        message: error.to_string(),
                        is_error: true,
                    },
                    PanelEvent::NeedsRedraw,
                ]
            }
        }
    }

    /// Discard the current session and open a fresh one in its place — the
    /// confirmed F8 delete, the same effect as `/clear`.
    pub(crate) fn perform_delete_session(&mut self) -> Vec<PanelEvent> {
        if let Some(old) = self.session.take() {
            discard(old);
        }
        self.switch_session(None);
        vec![PanelEvent::NeedsRedraw]
    }

    /// Offer to fork the current session (F5, `/fork`, or the `[≡]` menu's
    /// Fork session): the log is copied and the copy taken up in a new panel,
    /// so this one keeps working where it stands. The accepted answer comes
    /// back as `PanelCommand::Confirmed(FORK_SESSION_ACTION)`. Unlike a
    /// session switch this asks nothing of the run in flight: the copy is read
    /// off the flushed log, so a busy panel forks too and only its unfinished
    /// answer is missing from the copy. `focus` (`/fork <focus>`) has the
    /// copy compacted on it once it opens.
    pub(crate) fn ask_fork_session(&mut self, focus: Option<String>) -> Vec<PanelEvent> {
        let t = termide_i18n::t();
        self.fork.ask(focus);
        let Some(path) = self.session_path() else {
            self.notice(t.agent_notice_fork_no_session(), NoticeKind::Info);
            return vec![PanelEvent::NeedsRedraw];
        };
        let name = self
            .session
            .as_ref()
            .and_then(Session::name)
            .map(str::to_string);
        let id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let label = name
            .clone()
            .unwrap_or_else(|| t.agent_fork_this_session().to_string());
        let confirm = t.agent_fork_confirm_fmt(&label);
        // The log's id under the question, after the name when it has one.
        let message = match (name, id.is_empty()) {
            (_, true) => confirm,
            (Some(name), false) => format!("{confirm}\n{name} · {id}"),
            (None, false) => format!("{confirm}\n{id}"),
        };
        vec![PanelEvent::ShowConfirm {
            message,
            on_confirm: ConfirmAction::Custom(FORK_SESSION_ACTION.to_string()),
        }]
    }

    /// The confirmed F5: ask the app to copy this session's log and open the
    /// copy in a panel of its own. The panel copies nothing itself — the app
    /// owns panel creation and the configuration a new panel runs on — and this
    /// one goes on writing its own log, so both keep working.
    pub(crate) fn perform_fork_session(&mut self) -> Vec<PanelEvent> {
        let t = termide_i18n::t();
        let focus = self.fork.take_asked_focus();
        match self.session_path() {
            Some(path) => vec![PanelEvent::ForkAgentSession {
                session: path.to_path_buf(),
                cwd: self.cwd.clone(),
                focus,
            }],
            None => {
                self.notice(t.agent_notice_fork_no_session(), NoticeKind::Info);
                vec![]
            }
        }
    }

    /// Summarise the older part of the session now, on `focus` when given:
    /// whether the summary call went out. A refusal is a notice.
    pub(crate) fn compact_now(&mut self, focus: Option<String>) -> bool {
        match self.runtime.compact(focus) {
            Ok(()) => true,
            Err(PromptError::Busy) => {
                self.notice(termide_i18n::t().agent_notice_busy(), NoticeKind::Warn);
                false
            }
            Err(error) => {
                self.notice(Self::prompt_error_text(error), NoticeKind::Warn);
                false
            }
        }
    }

    /// Start a fork this panel has just opened on: with `focus`, the copy is
    /// compacted on it first, so that only what bears on it stays in the
    /// context; then `first` — the request the forking agent wrote, `None`
    /// for one the user forks and goes on in by hand — goes as another
    /// agent's message. An external agent is sent its own `/compact` once it
    /// has started, as a request, and only when the copy branched off its
    /// source's session (see [`Self::settle_fork_focus`]); a compaction that
    /// does not go out leaves the copy whole, and `first` goes at once.
    pub fn start_fork(&mut self, focus: Option<String>, first: Option<UserMessage>) {
        let focus = focus.filter(|focus| !focus.trim().is_empty());
        self.fork.hold(first);
        match focus {
            Some(focus) if self.external => {
                self.fork.await_agent(focus);
                self.settle_fork_focus();
            }
            Some(focus) => {
                if self.compact_now(Some(focus)) {
                    self.fork.compacting();
                }
            }
            None => {}
        }
        self.release_fork_first();
    }

    /// An external fork's focus, once its agent has started: sent as the
    /// agent's own `/compact <focus>` when the copy branched off its source's
    /// session and the agent offers that command. A copy opened anew is to be
    /// told the conversation before its first request, which would no longer
    /// be a command then, so it stays whole; so does one whose agent offers
    /// no `/compact` within [`FORK_COMMANDS_GRACE`] of starting — it lists
    /// its commands a moment after the session opens.
    pub(crate) fn settle_fork_focus(&mut self) {
        if self.runtime.is_starting() {
            return;
        }
        let Some((focus, started)) = self.fork.agent_started() else {
            return;
        };
        if self.runtime.awaits_recap() {
            log::info!("agent fork: a copy opened anew stays whole, not compacted on its focus");
        } else if self.agent_command(COMPACT_COMMAND).is_some() {
            let text = format!("/{COMPACT_COMMAND} {focus}");
            let events = self.send_as(text.clone(), Some(text));
            self.pending_events.extend(events);
            self.fork.compacting();
            return;
        } else if started.elapsed() < FORK_COMMANDS_GRACE {
            return;
        } else {
            log::info!("agent fork: the agent offers no /{COMPACT_COMMAND}; the copy stays whole");
        }
        self.fork.stays_whole();
    }

    /// Send a fork's first request once nothing it waits for is under way:
    /// whether it went.
    pub(crate) fn release_fork_first(&mut self) -> bool {
        if self.is_busy() {
            return false;
        }
        let Some(first) = self.fork.release() else {
            return false;
        };
        if let Err(error) = self.deliver(first) {
            self.notice(error, NoticeKind::Warn);
        }
        true
    }

    /// Apply what the runtime has sent so far, so the log holds every
    /// message the run has finished: a fork of the session made now copies
    /// the reply whose call asked for it.
    pub fn flush_runtime(&mut self) {
        for event in self.runtime.drain() {
            self.apply(event);
        }
    }

    /// The banner's directory: ask the app to let the user pick another one
    /// to work in. Only a session nothing was sent to moves, so no message
    /// or tool call is left pointing at the directory it was made in.
    pub(crate) fn ask_change_cwd(&mut self) -> Vec<PanelEvent> {
        if !self.is_fresh() || self.is_busy() {
            return Vec::new();
        }
        vec![PanelEvent::ChangeAgentCwd {
            session: self.session_path().map(std::path::Path::to_path_buf),
            cwd: self.cwd.clone(),
        }]
    }

    /// A read-only summary of the current session, shown in an info modal
    /// (F3, the `[≡]` menu's "Session info", or `/usage`).
    pub(crate) fn session_summary(&self) -> Vec<PanelEvent> {
        let t = termide_i18n::t();
        let name = self
            .session
            .as_ref()
            .and_then(Session::name)
            .map(str::to_string)
            .unwrap_or_else(|| t.ai_session_untitled().to_string());
        let messages = self
            .transcript
            .items()
            .iter()
            .filter(|item| {
                matches!(item, Item::User { .. } | Item::Assistant { .. })
                    || crate::transcript::peer_message_subject(item).is_some()
            })
            .count();
        let mut rows: Vec<(String, String)> = vec![(t.agent_info_session().into(), name)];
        if let Some(session) = self.session.as_ref() {
            if let Some(id) = session
                .path()
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_string)
            {
                rows.push((t.agent_info_log().into(), id));
            }
        }
        rows.push((t.agent_info_agent().into(), self.agent.clone()));
        rows.push((t.agent_info_provider().into(), self.connection_display()));
        rows.push((t.agent_info_model().into(), self.model_name(&self.model.id)));
        rows.push((
            t.agent_info_mode().into(),
            self.mode.get().label().to_string(),
        ));
        rows.push((
            t.agent_info_directory().into(),
            shorten_path(&self.cwd, usize::MAX),
        ));
        if let Some(session) = self.session.as_ref() {
            rows.push((
                t.agent_info_created().into(),
                local_minute(session.header().created),
            ));
            if let Some(last) = session.entries().last().map(|e| e.timestamp) {
                rows.push((t.agent_info_last_active().into(), local_minute(last)));
            }
            let compactions = session
                .entries()
                .iter()
                .filter(|e| matches!(e.kind, EntryKind::Compaction { .. }))
                .count();
            rows.push((t.agent_info_messages().into(), messages.to_string()));
            rows.push((t.agent_info_compactions().into(), compactions.to_string()));
        } else {
            rows.push((t.agent_info_messages().into(), messages.to_string()));
        }
        // Who spent the tokens and on which model, from the log, so a reopened
        // session shows it all, and from the subagents' logs: their models
        // and their own reviewers; what the context is made of, and what
        // each tool's results cost as later calls read them again. The
        // breakdowns are rendered together so their bars line up.
        let mut breakdown = Vec::new();
        let mut cleaning = None;
        if let Some(session) = self.session.as_ref() {
            let spending = session.spending_with_subagents();
            rows.extend(crate::spending::spending_figures(&spending));
            cleaning = crate::spending::cleaning_row(session);
            breakdown.extend(crate::spending::spending_rows(&spending, |id| {
                self.model_name(id)
            }));
            let load = ContextLoad::of(session, &self.runtime_config.compaction_prompts);
            let (system, tools) = self.context_head();
            // An external agent's fill, when it told it, holds its own part
            // too; the built-in loop's is all the parts above.
            let fill = (self.external
                && (self.runtime.context_usage().is_some() || self.meter.logged_fill().is_some()))
            .then_some(self.meter.context());
            breakdown.extend(crate::spending::context_rows(&load, system, tools, fill));
        }
        let mut rendered = crate::spending::render(breakdown);
        let mut take = |label: &str| {
            rendered
                .iter()
                .position(|(key, _)| key == label)
                .map(|at| rendered.remove(at))
        };
        rows.extend(cleaning);
        rows.push((t.agent_info_tokens().into(), self.token_totals()));
        rows.push((
            t.agent_info_context().into(),
            format!(
                "{} / {}",
                format_tokens(self.meter.context()),
                format_tokens(self.model.context_window)
            ),
        ));
        rows.extend(take(t.agent_info_context_parts()));
        rows.extend(take(t.agent_info_spent_by()));
        rows.extend(take(t.agent_info_by_model()));
        rows.extend(take(t.agent_info_by_tool()));
        vec![PanelEvent::ShowSessionUsage { rows }]
    }

    /// What termide put at the head of the model's context, in estimated
    /// tokens: its system prompt, when the model works under it, and the
    /// definitions of the tools it serves the model. `None` for what the
    /// model does not have from termide: an external agent's own prompt.
    fn context_head(&self) -> (Option<u64>, Option<u64>) {
        let estimate = |chars: usize| Some((chars / 4) as u64);
        let system = if self.runtime.capabilities().takes_system_prompt {
            estimate(self.effective_system_prompt().chars().count())
        } else {
            None
        };
        let served = if !self.external || self.runtime.capabilities().runs_host_tools {
            Some(self.tools.specs())
        } else if self.runtime.capabilities().takes_mcp_tools {
            Some(self.companions_served().specs())
        } else {
            None
        };
        let tools = served.and_then(|specs| {
            estimate(
                specs
                    .iter()
                    .map(|spec| {
                        spec.name.len()
                            + spec.description.chars().count()
                            + spec.parameters.to_string().chars().count()
                    })
                    .sum(),
            )
        });
        (system, tools)
    }

    /// Put the last request's files back, rewind the session to before it
    /// and rebuild the agent from there.
    pub(crate) fn perform_undo(&mut self) -> Vec<PanelEvent> {
        let Some(store) = self.checkpoints.clone() else {
            return vec![];
        };
        let undone = store.lock_ok().undo_last();
        let undone = match undone {
            Ok(undone) => undone,
            Err(error) => {
                self.notice(
                    termide_i18n::t().agent_notice_cannot_undo_fmt(&error.to_string()),
                    NoticeKind::Error,
                );
                return vec![PanelEvent::NeedsRedraw];
            }
        };
        let mut events: Vec<PanelEvent> = undone
            .files
            .iter()
            .map(|path| PanelEvent::FileChangedOnDisk(path.clone()))
            .collect();
        if let Some(session) = &mut self.session {
            if let Err(error) = session.rewind_to(undone.leaf_before.as_deref()) {
                log::warn!("agent session rewind failed: {error}");
            }
        }
        // Undoing the conversation leaves the mode the user is in.
        self.log_mode(self.mode.get());
        let count = undone.files.len();
        let session = self.session.take();
        self.switch_session(session);
        let t = termide_i18n::t();
        self.notice(
            t.agent_notice_undid_fmt(count, t.pluralize(count, "file")),
            NoticeKind::Info,
        );
        self.notice_not_restored(&undone.failed, undone.kept.as_slice());
        events.push(PanelEvent::NeedsRedraw);
        events
    }

    /// Say which `failed` files an undo could not put back, and in which
    /// folders their originals are `kept`; nothing when all are back.
    pub(crate) fn notice_not_restored(&mut self, failed: &[PathBuf], kept: &[PathBuf]) {
        let list = |paths: &[PathBuf]| {
            let paths: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
            paths.join(", ")
        };
        let t = termide_i18n::t();
        if !failed.is_empty() {
            self.notice(
                t.agent_notice_not_restored_fmt(&list(failed)),
                NoticeKind::Error,
            );
        }
        if !kept.is_empty() {
            self.notice(
                t.agent_notice_originals_kept_fmt(&list(kept)),
                NoticeKind::Warn,
            );
        }
    }
}
