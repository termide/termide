//! Submitting the prompt: the built-in slash commands, prompt templates and
//! skills, runs and their queue, `/loop`, `/goal`, pausing, and project
//! command scripts.

use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use termide_agent_core::{
    AgentCommand, CancelToken, CommandScript, Decision, DefinitionProblem, GoalOutcome, LockExt,
    Message, Mode, PromptError, Session, SkillInfo, Timing, UserMessage,
};
use termide_core::{Panel, PanelEvent};
use termide_ui::ChoiceForm;

use crate::pending::Pending;
use crate::session_ops::discard;
use crate::{
    builtin_names, millis, now_hms, slash, transcript, unfinished, Activity, AgentPanel, GoalTask,
    Item, LoopTask, NoticeKind, Phase, BUILTINS, CHANGES_COMMAND, CLEAR_COMMAND, COMPACT_COMMAND,
    CONTINUE_COMMAND, FORK_COMMAND, GOAL_COMMAND, GOAL_IDLE_TURNS, GOAL_JUDGE_BUSY_DELAY,
    GOAL_JUDGE_RETRIES, GOAL_JUDGE_RETRY_DELAY, HANDOFF_COMMAND, LOOP_COMMAND, LOOP_MAX_ITERATIONS,
    MCP_COMMAND, NAME_COMMAND, NEW_COMMAND, PAUSE_COMMAND, PROMPT_COMMAND, RENAME_ACTION,
    RENAME_COMMAND, SHOW_PROMPT_ACTION, TRUST_COMMAND, UNDO_COMMAND, USAGE_COMMAND,
};

/// The opening of [`goal_continuation`], to tell its turns in the transcript.
const GOAL_CONTINUATION: &str = "The goal is not reached yet. Keep working toward it.";

/// The work turn a `/goal` sends when the judge says the goal is not yet
/// reached: the goal restated, plus the one thing the judge found still
/// missing, so the agent keeps working from where it fell short.
pub(crate) fn goal_continuation(goal: &str, reason: &str) -> String {
    let reason = reason.trim();
    if reason.is_empty() {
        format!("{GOAL_CONTINUATION}\nGoal: {goal}")
    } else {
        format!("{GOAL_CONTINUATION}\nGoal: {goal}\nStill missing: {reason}")
    }
}

/// Split `/loop` arguments into an optional interval and the prompt. When the
/// first word is a duration (`30s`, `5m`, `2h`, or a bare count of seconds) it
/// is the interval and the rest is the prompt; otherwise the whole thing is the
/// prompt (a self-paced loop).
pub(crate) fn parse_loop_args(args: &str) -> (Option<Duration>, &str) {
    match args.split_once(char::is_whitespace) {
        // A duration as the first word is the interval; the rest is the prompt.
        Some((first, rest)) if parse_duration(first).is_some() => {
            (parse_duration(first), rest.trim())
        }
        // No interval (a lone word, or the first word is not a duration): the
        // whole thing is the prompt, a self-paced loop.
        _ => (None, args),
    }
}

/// Parse a duration like `30s`, `5m`, `2h`, or a bare count of seconds.
pub(crate) fn parse_duration(token: &str) -> Option<Duration> {
    termide_agent_core::parse_interval(token)
}

/// `/<name> args` at the start of a message: the command name and the
/// rest. `skill:` may prefix the name (see `slash`). A word with further
/// slashes (`/usr/bin`) is text, not a command.
pub(crate) fn slash_command(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix('/')?;
    let (name, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let bare = name.strip_prefix(slash::SKILL_PREFIX).unwrap_or(name);
    if bare.is_empty()
        || !bare
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    Some((name, args.trim()))
}

impl AgentPanel {
    /// Send the input box: a new run when idle, a steering message while
    /// the agent works.
    pub fn submit(&mut self) -> Vec<PanelEvent> {
        // Held pastes are spliced back in before anything reads the message, so
        // the full content is what a command, a template or the model sees.
        let typed = self.input_area().text();
        // Pictures go with the request the model gets, whichever arm makes it.
        let pictures = self.held_pictures(&typed);
        let text = self.expand_pastes(&typed);
        let text = text.trim().to_string();
        if text.is_empty() {
            return vec![];
        }
        // Nothing is sent on another termide's session; the input keeps the
        // text for once it is taken up.
        if self.refuse_held() {
            return vec![PanelEvent::NeedsRedraw];
        }
        self.completion = None;
        self.history_pos = None;
        self.draft.clear();
        // In shell mode the input is a command, run in the shell here and now
        // and never sent to the model as a request: the user typed it, so it
        // needs no permission card, and what it printed joins the context as
        // theirs. Only the mode makes a command — text that merely opens with
        // `$` is a message — and it is checked before the slash arms, so a
        // path like `/usr/bin/env` is never read as a command name.
        // The mode is for this one command: the next is switched on again.
        if self.shell_mode {
            self.shell_mode = false;
            self.clear_input();
            return self.run_confirmed_command(text);
        }
        // What reaches `send` through a slash arm was expanded from this.
        let command = slash_command(&text).map(|_| text.clone());
        // An external agent's own `/compact` replaces termide's, which it
        // cannot run.
        let agent_compacts = self.external && self.agent_command(COMPACT_COMMAND).is_some();
        let text = match slash_command(&text) {
            Some((UNDO_COMMAND, _)) => {
                self.clear_input();
                return self.ask_undo();
            }
            Some((CHANGES_COMMAND, _)) => {
                self.clear_input();
                return self.open_review();
            }
            Some((COMPACT_COMMAND, _)) if agent_compacts => text.clone(),
            Some((COMPACT_COMMAND, focus)) => {
                // Built in: summarise the older part of the session now.
                let focus = (!focus.is_empty()).then(|| focus.to_string());
                if self.compact_now(focus) {
                    self.clear_input();
                }
                return vec![PanelEvent::NeedsRedraw];
            }
            Some((NEW_COMMAND, _)) => {
                // Start fresh, leaving the current session in the list (empty
                // ones are still dropped by `switch_session`).
                self.clear_input();
                self.switch_session(None);
                return vec![PanelEvent::NeedsRedraw];
            }
            Some((FORK_COMMAND, focus)) => {
                // With a focus, the copy is compacted on it once it opens.
                self.clear_input();
                return self.ask_fork_session((!focus.is_empty()).then(|| focus.to_string()));
            }
            Some((CLEAR_COMMAND, _)) => {
                // Like `/new`, but the current session is deleted rather than
                // kept, so there is nothing to resume back to.
                if self.is_busy() {
                    self.notice(termide_i18n::t().agent_notice_busy(), NoticeKind::Warn);
                    return vec![PanelEvent::NeedsRedraw];
                }
                self.clear_input();
                if let Some(old) = self.session.take() {
                    discard(old);
                }
                self.switch_session(None);
                return vec![PanelEvent::NeedsRedraw];
            }
            Some((RENAME_COMMAND | NAME_COMMAND, args)) => {
                // With a name, rename now; without one, open the same prompt as
                // the `[≡]` menu and F2.
                self.clear_input();
                if args.is_empty() {
                    return self.handle_status_action(RENAME_ACTION);
                }
                if !self.rename_session(args) {
                    self.notice(
                        termide_i18n::t().agent_notice_no_log_to_name(),
                        NoticeKind::Warn,
                    );
                }
                return vec![PanelEvent::NeedsRedraw];
            }
            Some((PAUSE_COMMAND, _)) => {
                self.clear_input();
                if !self.runtime.capabilities().can_pause {
                    self.notice(
                        Self::prompt_error_text(PromptError::Unsupported),
                        NoticeKind::Info,
                    );
                } else if !self.request_pause() {
                    self.notice(
                        termide_i18n::t().agent_notice_nothing_to_pause(),
                        NoticeKind::Info,
                    );
                }
                return vec![PanelEvent::NeedsRedraw];
            }
            Some((CONTINUE_COMMAND, _)) => {
                self.clear_input();
                if self.paused {
                    self.resume();
                } else if self.pause_requested {
                    // The run has not reached the pause yet: withdraw it.
                    self.cancel_pause();
                } else if self.is_busy() {
                    self.notice(
                        termide_i18n::t().agent_notice_already_running(),
                        NoticeKind::Info,
                    );
                } else if self.retry_wait.is_some() || self.retry_ready {
                    // A failed request: tried again now.
                    self.retry_now();
                } else {
                    self.notice(
                        termide_i18n::t().agent_notice_nothing_to_continue(),
                        NoticeKind::Info,
                    );
                }
                return vec![PanelEvent::NeedsRedraw];
            }
            Some((LOOP_COMMAND, args)) => {
                self.clear_input();
                let args = args.trim();
                // Bare `/loop` only reports: stopping takes `stop` or `off`.
                if args.is_empty() {
                    let text = self
                        .loop_status()
                        .unwrap_or_else(|| termide_i18n::t().agent_notice_loop_usage().to_string());
                    self.notice(&text, NoticeKind::Info);
                    return vec![PanelEvent::NeedsRedraw];
                }
                if args == "stop" || args == "off" {
                    self.stop_loop();
                    return vec![PanelEvent::NeedsRedraw];
                }
                let (interval, prompt) = parse_loop_args(args);
                let (prompt, until) = termide_agent_core::split_until(prompt);
                if prompt.is_empty() {
                    self.notice(
                        termide_i18n::t().agent_notice_loop_usage(),
                        NoticeKind::Info,
                    );
                    return vec![PanelEvent::NeedsRedraw];
                }
                return self.start_loop(prompt.to_string(), interval, until.map(str::to_string));
            }
            Some((GOAL_COMMAND, args)) => {
                self.clear_input();
                let args = args.trim();
                // Bare `/goal` only reports: stopping takes `stop` or `off`.
                if args.is_empty() {
                    let text = self
                        .goal_status()
                        .unwrap_or_else(|| termide_i18n::t().agent_notice_goal_usage().to_string());
                    self.notice(&text, NoticeKind::Info);
                    return vec![PanelEvent::NeedsRedraw];
                }
                if args == "stop" || args == "off" {
                    self.stop_goal();
                    return vec![PanelEvent::NeedsRedraw];
                }
                // While the agent works, the goal joins the run in flight as a
                // steering message, like `/loop`; the judge takes over once the
                // run ends.
                return self.start_goal(args.to_string(), command);
            }
            Some((HANDOFF_COMMAND, _)) => {
                self.clear_input();
                return self.start_handoff();
            }
            Some((USAGE_COMMAND, _)) => {
                self.clear_input();
                return self.session_summary();
            }
            Some((PROMPT_COMMAND, _)) => {
                self.clear_input();
                return self.handle_status_action(SHOW_PROMPT_ACTION);
            }
            Some((MCP_COMMAND, args)) => {
                self.clear_input();
                self.mcp_command(args);
                return vec![PanelEvent::NeedsRedraw];
            }
            Some((TRUST_COMMAND, args)) => {
                self.clear_input();
                self.trust_command(args);
                return vec![PanelEvent::NeedsRedraw];
            }
            Some((name, args)) => match slash::resolve(
                name,
                self.catalog.prompts(),
                self.catalog.commands(),
                self.catalog.skills(),
            ) {
                Some(slash::SlashTarget::Template(template)) => template.expand(args),
                Some(slash::SlashTarget::Script(script)) => {
                    // A command script: its output becomes the request, once
                    // it has run (and, for a project's script, been allowed).
                    self.clear_input();
                    self.run_command(script, args.to_string());
                    return vec![PanelEvent::NeedsRedraw];
                }
                // A skill switched off in the toolset still runs by hand: that
                // keeps it out of the model's context, not away from the user.
                Some(slash::SlashTarget::Skill(skill)) => match skill.load(args) {
                    Ok(loaded) => loaded.text,
                    Err(error) => {
                        self.notice(error, NoticeKind::Warn);
                        return vec![PanelEvent::NeedsRedraw];
                    }
                },
                // The agent's own command goes to it as typed.
                None if self.agent_command(name).is_some() => text.clone(),
                None => {
                    let mut names: Vec<String> =
                        self.catalog.prompts().into_iter().map(|p| p.name).collect();
                    names.extend(self.agent_commands().into_iter().map(|c| c.name));
                    names.extend(self.catalog.commands().into_iter().map(|c| c.name));
                    names.extend(self.slash_skills().into_iter().map(|(name, _)| name));
                    names.extend(
                        BUILTINS
                            .iter()
                            .filter(|b| self.offers(b.offer))
                            .map(|b| b.name.to_string()),
                    );
                    self.notice(
                        termide_i18n::t().agent_notice_no_command_fmt(name, &names.join(", ")),
                        NoticeKind::Warn,
                    );
                    return vec![PanelEvent::NeedsRedraw];
                }
            },
            None => text,
        };
        // A model left to the provider is known once its list arrives; until
        // then there is nothing to send to, and the text stays to send later.
        if !self.external && self.model.id.is_empty() {
            self.notice(
                termide_i18n::t().agent_notice_model_pending(),
                NoticeKind::Warn,
            );
            return vec![PanelEvent::NeedsRedraw];
        }
        self.clear_input();
        self.send_with(text, command, pictures)
    }

    /// The commands the external agent offers of its own.
    pub(crate) fn agent_commands(&self) -> Vec<AgentCommand> {
        if self.external {
            self.runtime.agent_commands()
        } else {
            Vec::new()
        }
    }

    /// The external agent's own command `name`, when it offers one.
    pub(crate) fn agent_command(&self, name: &str) -> Option<AgentCommand> {
        self.agent_commands()
            .into_iter()
            .find(|command| command.name == name)
    }

    /// Send `text` as the next request: a new run when idle, a steering
    /// message while the agent works.
    pub(crate) fn send(&mut self, text: String) -> Vec<PanelEvent> {
        self.send_as(text, None)
    }

    /// [`Self::send`] for text a typed `/name args` produced: the transcript
    /// and the input history show the command, the model gets the text.
    pub(crate) fn send_as(&mut self, text: String, command: Option<String>) -> Vec<PanelEvent> {
        self.send_with(text, command, Vec::new())
    }

    /// [`Self::send_as`] with `pictures` attached, as `(media_type, base64
    /// data)`.
    pub(crate) fn send_with(
        &mut self,
        text: String,
        command: Option<String>,
        pictures: Vec<(String, String)>,
    ) -> Vec<PanelEvent> {
        let message = UserMessage::text(text)
            .with_command(command)
            .with_images(pictures);
        self.send_message(message)
    }

    /// Send `message`: as the next request, or queued for the running one.
    pub(crate) fn send_message(&mut self, message: UserMessage) -> Vec<PanelEvent> {
        self.follow = true;
        // Work goes on in this mode: a plan made later returns to it.
        let mode = self.mode.get();
        if mode != Mode::Plan {
            self.working_mode = mode;
        }
        // Recorded even when never switched to, so a reopened session goes
        // on in it rather than in whatever the configuration says by then,
        // and an agent session resumed in plan mode is told it is off later.
        self.log_mode(mode);
        self.count_hops(&message);
        // A run standing at a pause for a switch goes on by itself once the
        // switch is made: the message waits for it there, rather than start a
        // run on the connection being left.
        if self.is_busy() || self.waits_to_switch() {
            let from_user = message.origin.is_none();
            // The message waits in the state strip until the agent takes it,
            // then shows as a user block.
            self.queued_texts
                .push_back((message.typed(), Instant::now()));
            self.runtime.steer(message);
            self.set_queued(self.runtime.queue_lens());
            // A task the run waits on would keep the user's message from
            // the agent until it ends: it goes on in the background instead.
            // Another agent's message waits, as it would for any call.
            if from_user {
                crate::live::ask_aside(self.panel_id);
            }
        } else {
            // A new request takes over from a failed one, and from a wait to
            // try it again.
            if self.retry_wait.take().is_some() {
                self.notice(
                    termide_i18n::t().agent_notice_retry_cancelled(),
                    NoticeKind::Info,
                );
            }
            // The new request answers the failed one: the log is told, so a
            // session reopened later does not ask about it again.
            self.sync_retry();
            self.retry_attempts = 0;
            self.retry_ready = false;
            self.restarted = false;
            // A fresh turn starts: surface the system prompt as a folded `#`
            // block when it is new or has changed since it was last shown, so it
            // sits just above this message.
            let system = self.effective_system_prompt();
            if system != self.shown_system {
                self.transcript.push(Item::System {
                    text: system.clone(),
                });
                self.shown_system = system;
            }
            // A request starts: from here on the files it touches are kept
            // for /undo, together with where the conversation stood.
            if let Some(store) = &self.checkpoints {
                let leaf = self
                    .session
                    .as_ref()
                    .and_then(Session::undo_point)
                    .map(str::to_string);
                store.lock_ok().begin_run(leaf);
            }
            let message = self.begin_review(message);
            match self.runtime.prompt(message) {
                Ok(()) => {
                    self.busy = true;
                    // A list carried through to its end stayed in sight
                    // until the next request: this one.
                    if termide_agent_core::checklist::all_done(&self.checklist) {
                        self.set_checklist(Vec::new());
                    }
                    // The answers of the delegates stopped with the last run
                    // go with this one, as messages queued to it.
                    let held = std::mem::take(&mut self.held_reports);
                    if !held.is_empty() {
                        self.log_held_reports();
                    }
                    for report in held {
                        self.send_message(report);
                    }
                }
                Err(error) => self.notice(
                    termide_i18n::t()
                        .agent_notice_cannot_start_fmt(&Self::prompt_error_text(error)),
                    NoticeKind::Error,
                ),
            }
        }
        vec![PanelEvent::NeedsRedraw]
    }

    /// Run a command the user typed in shell mode, on a thread, so the UI stays
    /// alive while it runs. A command confirmed on a `suggest_command` card
    /// goes through the same runner, but on the agent thread inside the call
    /// that asked, so its output comes back as that call's result rather than
    /// through here. `Err`s from the runner (no shell, a spawn failure) and a
    /// non-zero exit both land in `poll_shell_job`; only the first is red.
    pub(crate) fn run_confirmed_command(&mut self, command: String) -> Vec<PanelEvent> {
        let t = termide_i18n::t();
        let Some(runner) = self.runtime_config.shell_run.clone() else {
            self.notice(t.agent_notice_bang_unavailable(), NoticeKind::Warn);
            return vec![PanelEvent::NeedsRedraw];
        };
        if self.shell_job.is_some() {
            self.notice(t.agent_notice_bang_running(), NoticeKind::Warn);
            return vec![PanelEvent::NeedsRedraw];
        }
        let (tx, rx) = mpsc::channel();
        let cancel = CancelToken::new();
        self.shell_cancel = Some(cancel.clone());
        let status = t.agent_notice_bang_running_cmd_fmt(&command);
        std::thread::spawn(move || {
            let start = std::time::Instant::now();
            let outcome = runner.run(&command, &cancel);
            let _ = tx.send((command, outcome, millis(start.elapsed())));
        });
        self.shell_job = Some(rx);
        vec![
            PanelEvent::SetStatusMessage {
                message: status,
                is_error: false,
            },
            PanelEvent::NeedsRedraw,
        ]
    }

    /// Take in a finished hand-run command: its output goes under the command
    /// in the transcript and into the model's context as the user's own.
    pub(crate) fn poll_shell_job(&mut self) -> bool {
        let taken = self.shell_job.as_ref().map(Receiver::try_recv);
        let (command, outcome, duration_ms) = match taken {
            Some(Ok(done)) => done,
            Some(Err(mpsc::TryRecvError::Empty)) | None => return false,
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.shell_job = None;
                self.shell_cancel = None;
                self.notice(
                    termide_i18n::t().agent_notice_bang_dropped(),
                    NoticeKind::Error,
                );
                return true;
            }
        };
        self.shell_job = None;
        self.shell_cancel = None;
        let (output, failed) = match outcome {
            Ok(out) => (out.text, out.failed),
            Err(error) => (error, true),
        };
        let output = if output.trim().is_empty() {
            termide_i18n::t().command_report_no_output().to_string()
        } else {
            output
        };
        // The model reads it as a message the user ran: the command is their
        // intent, and the output travels with it as content, not as a request.
        let message = UserMessage::text(output)
            .with_ran(command)
            .with_ran_failed(failed);
        // Between runs the message joins the transcript through `update`;
        // during one it steers, arriving at the next boundary — dropping it
        // would leave the agent working without what the user just ran. A
        // steered message comes back as `MessageEnd` and is logged then, so
        // only this path writes it here; the log is what a session reopened
        // later reads, and without it the command and its output would be
        // gone from the next start.
        let logged = Message::User(message.clone());
        let delivered = if self.is_busy() {
            // It waits in the state strip, as a steered message does, and
            // shows as its block once the agent takes it.
            self.queued_texts
                .push_back((message.typed(), Instant::now()));
            self.runtime.steer(message);
            self.set_queued(self.runtime.queue_lens());
            Ok(())
        } else {
            if let Some(item) =
                transcript::user_command_item(&message, now_hms(), Some(duration_ms))
            {
                self.transcript.push(item);
            }
            if let Some(session) = &mut self.session {
                let timing = Timing::Tool {
                    duration_ms,
                    waited_ms: None,
                };
                if let Err(error) = session.append_timed_message(&logged, Some(timing)) {
                    log::warn!("agent session write failed: {error}");
                }
            }
            self.runtime.update(Box::new(move |agent| {
                agent.append_context(logged);
            }))
        };
        if let Err(error) = delivered {
            log::debug!("cannot add a hand-run command to the context: {error}");
        }
        self.pending_events.push(PanelEvent::SetStatusMessage {
            message: if failed {
                termide_i18n::t().agent_notice_bang_failed()
            } else {
                termide_i18n::t().agent_notice_bang_done()
            }
            .to_string(),
            is_error: failed,
        });
        true
    }

    /// Stop the hand-run command in flight, if there is one. Returns whether
    /// there was one, so Esc does not also abort a run.
    pub(crate) fn cancel_user_command(&mut self) -> bool {
        let Some(cancel) = self.shell_cancel.take() else {
            return false;
        };
        cancel.cancel();
        self.notice(
            termide_i18n::t().agent_notice_bang_stopped(),
            NoticeKind::Info,
        );
        true
    }

    /// Let go of what the user has running in the session being left: its
    /// output belongs to that conversation, not to the next one. A hand-run
    /// command is stopped; a command script ends on its own, unheard.
    pub(crate) fn drop_user_commands(&mut self) {
        let t = termide_i18n::t();
        if let Some(cancel) = self.shell_cancel.take() {
            cancel.cancel();
        }
        let message = if self.shell_job.take().is_some() {
            t.agent_notice_bang_stopped()
        } else if self.command_run.is_some() {
            t.agent_notice_command_dropped()
        } else {
            return;
        };
        self.command_run = None;
        // On the status line: the transcript is about to be replaced.
        self.pending_events.push(PanelEvent::SetStatusMessage {
            message: message.to_string(),
            is_error: false,
        });
    }

    /// Run the next `/loop` iteration: send the loop's prompt as a fresh run,
    /// unless the safety cap has been reached.
    pub(crate) fn loop_step(&mut self) -> Vec<PanelEvent> {
        if self
            .loop_task
            .as_ref()
            .is_some_and(|t| t.iterations >= LOOP_MAX_ITERATIONS)
        {
            self.loop_task = None;
            self.notice(
                termide_i18n::t().agent_notice_loop_stopped_max_fmt(LOOP_MAX_ITERATIONS),
                NoticeKind::Warn,
            );
            self.raise_attention(true);
            return vec![PanelEvent::NeedsRedraw];
        }
        let Some(task) = self.loop_task.as_mut() else {
            return vec![PanelEvent::NeedsRedraw];
        };
        task.iterations += 1;
        task.next_at = None;
        task.due_ms = None;
        let prompt = task.prompt.clone();
        self.send(prompt)
    }

    /// Start a `/loop`: send `prompt` now, then again every `interval`, or
    /// back to back without one; with `until`, a judge checks that condition
    /// after each run and the loop ends once it is met. While the agent
    /// works, the first run joins it as a steering message.
    pub(crate) fn start_loop(
        &mut self,
        prompt: String,
        interval: Option<Duration>,
        until: Option<String>,
    ) -> Vec<PanelEvent> {
        let t = termide_i18n::t();
        self.notice(
            match interval {
                Some(d) => t.agent_notice_looping_every_fmt(&termide_i18n::duration(d)),
                None => t.agent_notice_looping().to_string(),
            },
            NoticeKind::Info,
        );
        self.loop_task = Some(LoopTask {
            prompt,
            interval,
            next_at: None,
            due_ms: None,
            iterations: 0,
            started: Instant::now(),
            until,
            judge_at: None,
            judging: false,
        });
        self.loop_step()
    }

    /// Ask the judge whether the loop's stop condition is met; the verdict
    /// arrives as a `GoalJudged` event, applied in [`Self::on_loop_verdict`].
    pub(crate) fn run_loop_judge(&mut self) -> Vec<PanelEvent> {
        let Some(condition) = self.loop_task.as_mut().and_then(|task| {
            task.judge_at = None;
            task.until.clone()
        }) else {
            return vec![PanelEvent::NeedsRedraw];
        };
        match self.runtime.judge(condition) {
            Ok(()) => {
                self.loop_judging = true;
                if let Some(task) = self.loop_task.as_mut() {
                    task.judging = true;
                }
                self.activity = Some(Activity {
                    prompt_tokens: self.meter.known_context(),
                    ..Activity::new(Phase::Judge)
                });
                self.notice(
                    termide_i18n::t().agent_notice_loop_checking(),
                    NoticeKind::Info,
                );
            }
            Err(PromptError::Busy) => {
                if let Some(task) = self.loop_task.as_mut() {
                    task.judge_at = Some(Instant::now() + GOAL_JUDGE_BUSY_DELAY);
                }
            }
            Err(error) => self.on_loop_judge_failed(&Self::prompt_error_text(error)),
        }
        vec![PanelEvent::NeedsRedraw]
    }

    /// Apply the judge's verdict on the loop's stop condition: met, or out
    /// of reach, ends the loop; otherwise — not yet, or waiting on something
    /// outside, which is what a loop waits for anyway — its next run is
    /// scheduled as usual.
    pub(crate) fn on_loop_verdict(&mut self, outcome: GoalOutcome, reason: &str) {
        if !self.take_loop_verdict() {
            return;
        }
        let t = termide_i18n::t();
        let reason = reason.trim();
        let ending = match (outcome, reason.is_empty()) {
            (GoalOutcome::Done, true) => {
                Some((t.agent_notice_loop_met().to_string(), NoticeKind::Info))
            }
            (GoalOutcome::Done, false) => {
                Some((t.agent_notice_loop_met_reason_fmt(reason), NoticeKind::Info))
            }
            (GoalOutcome::Impossible, true) => Some((
                t.agent_notice_loop_unreachable().to_string(),
                NoticeKind::Warn,
            )),
            (GoalOutcome::Impossible, false) => Some((
                t.agent_notice_loop_unreachable_reason_fmt(reason),
                NoticeKind::Warn,
            )),
            (GoalOutcome::Continue | GoalOutcome::Waiting, _) => None,
        };
        if let Some((msg, kind)) = ending {
            self.end_loop();
            self.notice(msg, kind);
            self.raise_attention(true);
            return;
        }
        self.schedule_loop_run();
    }

    /// A check of the loop's stop condition failed: the loop is not given up
    /// over it — the next run goes as scheduled, and is checked again.
    pub(crate) fn on_loop_judge_failed(&mut self, error: &str) {
        if !self.take_loop_verdict() {
            return;
        }
        self.notice(
            termide_i18n::t().agent_notice_loop_check_failed_fmt(error),
            NoticeKind::Warn,
        );
        self.schedule_loop_run();
    }

    /// Whether the verdict that just came in is the current loop's: false
    /// when the loop ended, or was replaced, while its check was in flight.
    fn take_loop_verdict(&mut self) -> bool {
        self.loop_task
            .as_mut()
            .is_some_and(|task| std::mem::take(&mut task.judging))
    }

    /// Schedule the loop's next run: after its interval, or at once.
    pub(crate) fn schedule_loop_run(&mut self) {
        if let Some(task) = self.loop_task.as_mut() {
            task.judge_at = None;
            task.next_at = Some(Instant::now() + task.interval.unwrap_or(Duration::ZERO));
            task.due_ms = task.interval.map(|wait| {
                termide_agent_core::now_millis()
                    .saturating_add(u64::try_from(wait.as_millis()).unwrap_or(u64::MAX))
            });
        }
    }

    /// End the loop and withdraw what it still has waiting in the queue, so
    /// it does not reach the model later as a plain message.
    fn end_loop(&mut self) {
        if let Some(task) = self.loop_task.take() {
            self.withdraw_queued(|message| message.typed() == task.prompt);
        }
    }

    /// Tell [`crate::live`] of the loop when it changed, for the `jobs` tool
    /// to list it to the panel's agent.
    pub(crate) fn publish_loop(&mut self) {
        let info = self.loop_task.as_ref().map(|task| crate::live::LoopInfo {
            prompt: task.prompt.clone(),
            interval: task.interval,
            until: task.until.clone(),
            iterations: task.iterations,
            max: LOOP_MAX_ITERATIONS,
        });
        if info != self.published_loop {
            crate::live::publish_loop(self.panel_id, info.clone());
            self.published_loop = info;
        }
        let goal = self.goal_task.is_some();
        if goal != self.published_goal {
            crate::live::publish_goal(self.panel_id, goal);
            self.published_goal = goal;
        }
    }

    /// The panel's agent stopped the loop through `jobs`: it ends as if
    /// the user had stopped it, and the user is told who did.
    pub(crate) fn stop_loop_by_agent(&mut self) {
        if self.loop_task.is_none() {
            return;
        }
        self.end_loop();
        self.notice(
            termide_i18n::t().agent_notice_loop_stopped_by_agent(),
            NoticeKind::Info,
        );
    }

    /// Start a `/goal`: work autonomously toward `goal`, a judge deciding after
    /// each turn whether it is reached. The first work turn is the goal itself,
    /// shown as `command` (the `/goal …` typed) so the text is not repeated.
    ///
    /// Set while a run is under way, the goal is taken at once — a stop or
    /// `/goal stop` ends it — but nothing joins the run: its first turn goes
    /// when the run ends, where the judge would otherwise come in.
    pub(crate) fn start_goal(&mut self, goal: String, command: Option<String>) -> Vec<PanelEvent> {
        let busy = self.is_busy();
        self.goal_task = Some(GoalTask {
            goal: goal.clone(),
            iterations: 0,
            started: Instant::now(),
            used_tools: false,
            idle_turns: 0,
            judge_at: None,
            judging: false,
            judge_failures: 0,
            first_turn: busy.then(|| command.clone()),
        });
        // At once, not at the next tick: the goal's first turn may delegate.
        self.publish_loop();
        self.notice(
            termide_i18n::t().agent_notice_goal_working(),
            NoticeKind::Info,
        );
        if busy {
            return vec![PanelEvent::NeedsRedraw];
        }
        self.send_goal_turn_as(goal, command)
    }

    /// The transcript block of the active goal's or loop's latest run: the
    /// last user block that is the goal itself, a continuation of it, or the
    /// loop's prompt. `None` before its first run shows.
    pub(crate) fn autorun_block(&self, kind: crate::render::Autorun) -> Option<usize> {
        let is_run = |text: &str| match kind {
            crate::render::Autorun::Goal => self.goal_task.as_ref().is_some_and(|task| {
                text == task.goal
                    || (text.starts_with(GOAL_CONTINUATION)
                        && text.contains(&format!("\nGoal: {}", task.goal)))
            }),
            crate::render::Autorun::Loop => self
                .loop_task
                .as_ref()
                .is_some_and(|task| text == task.prompt),
        };
        self.transcript
            .items()
            .iter()
            .rposition(|item| matches!(item, Item::User { text, .. } if is_run(text)))
    }

    /// `/loop stop` (and the strip's `✕`): end the loop and withdraw what it
    /// still has waiting in the queue; without one, show the usage.
    pub(crate) fn stop_loop(&mut self) {
        let t = termide_i18n::t();
        if self.loop_task.is_some() {
            self.end_loop();
            self.notice(t.agent_notice_loop_stopped(), NoticeKind::Info);
        } else {
            self.notice(t.agent_notice_loop_usage(), NoticeKind::Info);
        }
    }

    /// `/goal stop` (and the strip's `✕`): end the goal; without one, show
    /// the usage. A turn already under way runs to its end.
    pub(crate) fn stop_goal(&mut self) {
        let t = termide_i18n::t();
        if self.goal_task.take().is_some() {
            self.end_judging();
            self.notice(t.agent_notice_goal_stopped(), NoticeKind::Info);
        } else {
            self.notice(t.agent_notice_goal_usage(), NoticeKind::Info);
        }
    }

    /// Send one work turn of the active goal as a fresh run and count it.
    pub(crate) fn send_goal_turn(&mut self, prompt: String) -> Vec<PanelEvent> {
        self.send_goal_turn_as(prompt, None)
    }

    /// [`Self::send_goal_turn`], shown in the transcript as `command`.
    fn send_goal_turn_as(&mut self, prompt: String, command: Option<String>) -> Vec<PanelEvent> {
        let Some(task) = self.goal_task.as_mut() else {
            return vec![PanelEvent::NeedsRedraw];
        };
        task.iterations += 1;
        task.judge_at = None;
        task.used_tools = false;
        self.goal_errored = false;
        self.send_as(prompt, command)
    }

    /// Ask the judge whether the active goal is reached; the verdict arrives as
    /// a `GoalJudged` event, applied in [`AgentPanel::on_goal_verdict`].
    /// A goal set during a run sends its first turn here instead: there is
    /// nothing to judge before the agent has seen it.
    pub(crate) fn run_goal_judge(&mut self) -> Vec<PanelEvent> {
        if let Some(task) = self.goal_task.as_mut() {
            if let Some(command) = task.first_turn.take() {
                let goal = task.goal.clone();
                return self.send_goal_turn_as(goal, command);
            }
        }
        let goal = match self.goal_task.as_mut() {
            Some(task) => {
                task.judge_at = None;
                task.judging = true;
                task.goal.clone()
            }
            None => return vec![PanelEvent::NeedsRedraw],
        };
        match self.runtime.judge(goal) {
            Ok(()) => {
                // The call shows a live line like a model message's: the
                // clock ticks, and the model's progress where it reports it.
                self.activity = Some(Activity {
                    prompt_tokens: self.meter.known_context(),
                    ..Activity::new(Phase::Judge)
                });
                self.notice(
                    termide_i18n::t().agent_notice_goal_checking(),
                    NoticeKind::Info,
                );
            }
            // Not free yet — an external agent still starting after a
            // reopen, a side request under way: asked again shortly.
            Err(PromptError::Busy) => {
                if let Some(task) = self.goal_task.as_mut() {
                    task.judging = false;
                    task.judge_at = Some(Instant::now() + GOAL_JUDGE_BUSY_DELAY);
                }
            }
            // The agent is gone: a failed check, retried and then paused
            // like one, so the goal is not dropped over it.
            Err(PromptError::Stopped) => {
                self.on_goal_judge_failed(&Self::prompt_error_text(PromptError::Stopped));
            }
            Err(error) => {
                self.goal_task = None;
                self.notice(
                    termide_i18n::t()
                        .agent_notice_cannot_check_goal_fmt(&Self::prompt_error_text(error)),
                    NoticeKind::Warn,
                );
                self.raise_attention(true);
            }
        }
        vec![PanelEvent::NeedsRedraw]
    }

    /// Apply the judge's verdict: finish when the goal is reached or out of
    /// reach; otherwise send the next work turn with what is still missing —
    /// unless the last [`GOAL_IDLE_TURNS`] turns called no tool, when the
    /// goal waits at a pause instead of spinning.
    pub(crate) fn on_goal_verdict(&mut self, outcome: GoalOutcome, reason: &str) {
        let Some(task) = self.goal_task.as_mut() else {
            return;
        };
        task.judging = false;
        task.judge_failures = 0;
        let goal = task.goal.clone();
        let t = termide_i18n::t();
        let reason = reason.trim();
        match outcome {
            GoalOutcome::Done | GoalOutcome::Impossible => {
                self.goal_task = None;
                self.notice_goal_ending(outcome, reason);
                self.raise_attention(true);
                return;
            }
            // Sent back, an agent waiting on the user would only restate the
            // wait every turn, each a full model call: the goal pauses instead.
            GoalOutcome::Waiting => {
                task.idle_turns = 0;
                self.paused = true;
                self.restored = Some(unfinished::Restored::Autorun);
                self.notice(t.agent_notice_goal_waiting_fmt(reason), NoticeKind::Warn);
                self.raise_attention(true);
                return;
            }
            GoalOutcome::Continue if task.idle_turns >= GOAL_IDLE_TURNS => {
                task.idle_turns = 0;
                self.paused = true;
                self.restored = Some(unfinished::Restored::Autorun);
                self.notice(
                    t.agent_notice_goal_idle_paused_fmt(GOAL_IDLE_TURNS),
                    NoticeKind::Warn,
                );
                self.raise_attention(true);
                return;
            }
            GoalOutcome::Continue => {}
        }
        let prompt = goal_continuation(&goal, reason);
        let _ = self.send_goal_turn(prompt);
    }

    /// Record what the judge answered in the session log — while the goal
    /// it judged still goes: one stopped meanwhile takes no verdict, and a
    /// reopened session must not show it as reached.
    pub(crate) fn log_goal_verdict(
        &mut self,
        verdict: Result<(GoalOutcome, &str), &str>,
        reply: &str,
    ) {
        if self.goal_task.is_none() {
            return;
        }
        if let Some(session) = &mut self.session {
            if let Err(error) = session.append_goal_verdict(verdict, reply) {
                log::warn!("agent session write failed: {error}");
            }
        }
    }

    /// The notice a goal ends on: reached, or out of reach, with the
    /// judge's reason when it gave one. Shown when the verdict comes, and
    /// again when a session whose goal ended so is reopened.
    pub(crate) fn notice_goal_ending(&mut self, outcome: GoalOutcome, reason: &str) {
        let t = termide_i18n::t();
        let reason = reason.trim();
        let (msg, kind) = match (outcome, reason.is_empty()) {
            (GoalOutcome::Impossible, true) => (
                t.agent_notice_goal_impossible().to_string(),
                NoticeKind::Warn,
            ),
            (GoalOutcome::Impossible, false) => (
                t.agent_notice_goal_impossible_reason_fmt(reason),
                NoticeKind::Warn,
            ),
            (_, true) => (t.agent_notice_goal_reached().to_string(), NoticeKind::Info),
            (_, false) => (
                t.agent_notice_goal_reached_reason_fmt(reason),
                NoticeKind::Info,
            ),
        };
        self.notice(msg, kind);
    }

    /// A judge call failed: tried again after a wait, a few times; then the
    /// goal waits at a pause, where `/continue` judges it again and
    /// `/goal stop` ends it — the work so far is not given up over a
    /// failing check.
    pub(crate) fn on_goal_judge_failed(&mut self, error: &str) {
        let Some(task) = self.goal_task.as_mut() else {
            return;
        };
        task.judging = false;
        task.judge_failures += 1;
        let t = termide_i18n::t();
        if task.judge_failures <= GOAL_JUDGE_RETRIES {
            let wait = GOAL_JUDGE_RETRY_DELAY * task.judge_failures;
            task.judge_at = Some(Instant::now() + wait);
            self.notice(
                t.agent_notice_goal_check_retry_fmt(error, &termide_i18n::duration(wait)),
                NoticeKind::Warn,
            );
            return;
        }
        task.judge_at = None;
        task.judge_failures = 0;
        self.paused = true;
        self.restored = Some(unfinished::Restored::Autorun);
        self.notice(
            t.agent_notice_goal_check_paused_fmt(error),
            NoticeKind::Warn,
        );
        self.raise_attention(true);
    }

    pub fn abort(&mut self) {
        // The work handed to delegates stops with the run, held at a pause or
        // not; what those in the background answer waits for the next
        // request rather than starting a run the user has just stopped.
        crate::live::stop_with_run(self.panel_id);
        // Stopping also ends any running loop or goal, and withdraws what
        // the loop still has waiting in the queue, so it does not reach the
        // model later as a plain message.
        self.goal_task = None;
        self.end_judging();
        if let Some(task) = self.loop_task.take() {
            self.withdraw_queued(|message| message.typed() == task.prompt);
        }
        // A stop already under way needs no second request. The live line
        // ticks it while it lasts; the stopped answer then says it was
        // cancelled, so no notice stays behind.
        if self.is_busy() && self.stop_requested.is_none() {
            // What the user queued for the run comes back into the input
            // rather than going on its own after the stop (or, for an
            // external agent, being dropped with it): having stopped, they
            // decide whether to send it. A recalled request in the input
            // counts as typed.
            self.history_pos = None;
            self.unqueue();
            self.runtime.abort();
            self.stop_requested = Some(Instant::now());
        }
    }

    /// Take the queued messages `drop` matches out of the queue; the rest
    /// go back in their order.
    fn withdraw_queued(&mut self, drop: impl Fn(&UserMessage) -> bool) {
        if self.queued_texts.is_empty() {
            return;
        }
        let taken = self.runtime.take_queued();
        if !taken.iter().any(&drop) {
            for message in taken {
                self.runtime.steer(message);
            }
            return;
        }
        // What the agent already holds stays in the strip, leading; the
        // rest keep when they were sent.
        let sent = self.queued_texts.clone();
        self.queued_texts.truncate(self.runtime.queue_lens().0);
        for message in taken.into_iter().filter(|message| !drop(message)) {
            let text = message.typed();
            let since = sent
                .iter()
                .find(|(queued, _)| *queued == text)
                .map_or_else(Instant::now, |(_, since)| *since);
            self.queued_texts.push_back((text, since));
            self.runtime.steer(message);
        }
        self.set_queued(self.runtime.queue_lens());
    }

    /// Record the runtime's queue lengths and drop the steering texts the
    /// agent has taken (it takes them oldest first).
    pub(crate) fn set_queued(&mut self, queued: (usize, usize)) {
        self.queued = queued;
        while self.queued_texts.len() > queued.0 {
            self.queued_texts.pop_front();
        }
    }

    /// Ask the running agent to pause at its next step boundary. Returns
    /// whether a run was there to pause.
    pub(crate) fn request_pause(&mut self) -> bool {
        // A run standing at the pause of a switch still to be made would go
        // on by itself after it.
        let at_switch = self.waits_to_switch();
        if !(self.is_busy() || at_switch) || !self.runtime.capabilities().can_pause {
            return false;
        }
        // The pause is the user's from here on: a switch waiting for the
        // step's end is made on it, and the run waits for their `/continue`.
        self.switch.take_resume_run();
        if !at_switch {
            self.mark_pause_asked();
        }
        // The work handed to delegates waits with the run: the tasks in the
        // background, and the one the run waits on, which then holds the
        // run's pause with it until it is let go.
        crate::live::pause_all(self.panel_id);
        true
    }

    /// Ask the run to stop at its next step boundary for a switch to be made
    /// there. The tasks it handed over are not held as by a user's pause: the
    /// one the run waits on is part of the step, which would never end.
    pub(crate) fn request_switch_stop(&mut self) -> bool {
        if !self.is_busy() || !self.runtime.capabilities().stops_at_step {
            return false;
        }
        self.mark_pause_asked();
        true
    }

    /// The state strip shows the pending pause until the run reaches a step
    /// boundary.
    fn mark_pause_asked(&mut self) {
        self.runtime.pause();
        self.pause_requested = true;
        self.pause_requested_at = Instant::now();
    }

    /// Withdraw a pause asked for that the run has not reached yet: the
    /// delegates it had already held go on with it.
    pub(crate) fn cancel_pause(&mut self) {
        self.runtime.cancel_pause();
        self.pause_requested = false;
        // A switch that waited for the pause waits for the run's end.
        self.switch.take_resume_run();
        crate::live::resume_all(self.panel_id);
    }

    /// Resume the paused run. Its clock goes on from the request, and the
    /// pause's line keeps how long the pause lasted.
    pub(crate) fn resume(&mut self) {
        // Told to go on before the switch it paused for could be made, the
        // run goes on as it is, and the switch waits for its end.
        self.switch.take_resume_run();
        // A pause taken up from the log that is not a run to resume here:
        // the external agent is told to go on, or the goal or loop steps.
        if self.carry_on_restored() {
            // It carries on: what the pause held goes with it.
            crate::live::resume_all(self.panel_id);
            return;
        }
        match self.runtime.resume() {
            Ok(()) => {
                // Carrying a delegated task on: its answer is owed back.
                self.owe_carry_back();
                // The delegates held at the pause go on with the run.
                crate::live::resume_all(self.panel_id);
                self.busy = true;
                self.paused = false;
                self.resuming = true;
                self.end_pause();
            }
            Err(error) => self.notice(
                termide_i18n::t().agent_notice_cannot_continue_fmt(&Self::prompt_error_text(error)),
                NoticeKind::Warn,
            ),
        }
    }

    /// Give up a paused run: nothing is running, so there is nothing to
    /// abort; the pause ends where it stood, and so do a loop or goal it was
    /// part of. The calls it left unrun are closed by the next request.
    pub(crate) fn stop_paused(&mut self) {
        // What waited for a switch at the pause comes back to the input, as
        // with any stop.
        if self.waits_to_switch() {
            self.history_pos = None;
            self.unqueue();
            self.switch.take_resume_run();
        }
        // The pause is over with the run, and so is the work it held.
        crate::live::stop_with_run(self.panel_id);
        self.paused = false;
        self.restored = None;
        self.run_start = None;
        self.loop_task = None;
        self.goal_task = None;
        self.end_pause();
    }

    /// Freeze the pause's line at the pause's length, once it is over.
    pub(crate) fn end_pause(&mut self) {
        if let Some(start) = self.pause_start.take() {
            self.transcript.finish_pause(millis(start.elapsed()));
        }
    }

    /// Each skill as `/` reaches it: by its own name, or as `skill:<name>`
    /// when a built-in command, a template or a script takes the name.
    pub(crate) fn slash_skills(&self) -> Vec<(String, SkillInfo)> {
        let prompts = self.catalog.prompts();
        let commands = self.catalog.commands();
        self.catalog
            .skills()
            .into_iter()
            .map(|skill| {
                let name = skill.name.as_str();
                let taken = BUILTINS.iter().any(|b| b.name == name)
                    || prompts.iter().any(|p| p.name == name)
                    || commands.iter().any(|c| c.name == name);
                let reach = if taken {
                    format!("{}{name}", slash::SKILL_PREFIX)
                } else {
                    name.to_string()
                };
                (reach, skill)
            })
            .collect()
    }

    /// The `/name`s more than one kind defines, see [`slash::conflicts`].
    pub(crate) fn slash_conflicts(&self) -> Vec<slash::Conflict> {
        slash::conflicts(
            &builtin_names(),
            &self.catalog.prompts(),
            &self.catalog.commands(),
            &self.catalog.skills(),
        )
    }

    /// One warning per `/name` more than one kind defines.
    pub(crate) fn notice_slash_conflicts(&mut self) {
        for conflict in self.slash_conflicts() {
            self.notice(conflict.describe(), NoticeKind::Warn);
        }
    }

    /// One warning per front-matter key, tool name or tool text nothing reads.
    pub(crate) fn notice_definition_problems(&mut self) {
        let t = termide_i18n::t();
        for problem in self.catalog.definition_problems() {
            let text = match problem {
                DefinitionProblem::UnknownKey { file, key } => {
                    t.agent_notice_unknown_key_fmt(&file.display().to_string(), &key)
                }
                DefinitionProblem::UnknownTool { file } => {
                    t.agent_notice_unknown_tool_text_fmt(&file.display().to_string())
                }
                DefinitionProblem::EmptyToolText { file } => {
                    t.agent_notice_empty_tool_text_fmt(&file.display().to_string())
                }
                DefinitionProblem::UnknownToolName { file, name } => {
                    t.agent_notice_unknown_tool_name_fmt(&file.display().to_string(), &name)
                }
            };
            self.notice(text, NoticeKind::Warn);
        }
    }

    /// `/name args` names a command script: run it, or ask first when it
    /// came with the project and no rule or session grant covers it.
    pub(crate) fn run_command(&mut self, script: CommandScript, args: String) {
        let verdict = self.rules.evaluate("command", &script.name);
        if verdict == Some(Decision::Deny) {
            self.notice(
                termide_i18n::t().agent_notice_command_denied_fmt(&script.name),
                NoticeKind::Warn,
            );
            return;
        }
        let allowed = script.trusted
            || verdict == Some(Decision::Allow)
            || self.allowed_commands.contains(&script.name);
        if allowed {
            self.start_command(script, args);
            return;
        }
        let t = termide_i18n::t();
        let title = t.agent_command_run_title_fmt(&script.name, &script.path.display().to_string());
        let form = ChoiceForm::new(
            title.clone(),
            vec![
                t.agent_cmd_run_once().to_string(),
                t.agent_cmd_run_session().to_string(),
                t.agent_cmd_run_always().to_string(),
                t.agent_cmd_dont_run().to_string(),
            ],
        );
        self.pending_events.push(PanelEvent::Announce(title));
        self.pending = Some(Pending::Command { script, args, form });
    }

    /// Run the script on a thread; `tick` sends its output as the request.
    pub(crate) fn start_command(&mut self, script: CommandScript, args: String) {
        if self.command_run.is_some() {
            self.notice(
                termide_i18n::t().agent_notice_command_running(),
                NoticeKind::Warn,
            );
            return;
        }
        let (tx, rx) = mpsc::channel();
        let cwd = self.cwd.clone();
        let name = script.name.clone();
        // The request is headed by the command as typed.
        let command = if args.is_empty() {
            format!("/{name}")
        } else {
            format!("/{name} {args}")
        };
        std::thread::spawn(move || {
            let outcome = script.run(&args, &cwd);
            let _ = tx.send((command, outcome));
        });
        self.command_run = Some(rx);
        self.pending_events.push(PanelEvent::SetStatusMessage {
            message: termide_i18n::t().agent_running_command_fmt(&name),
            is_error: false,
        });
    }

    /// Take in a finished command script: its output goes out as a request.
    pub(crate) fn poll_command(&mut self) -> bool {
        let outcome = self.command_run.as_ref().map(Receiver::try_recv);
        match outcome {
            Some(Ok((command, Ok(text)))) => {
                self.command_run = None;
                self.send_as(text, Some(command));
                true
            }
            Some(Ok((_, Err(error)))) => {
                self.command_run = None;
                self.notice(error, NoticeKind::Error);
                true
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.command_run = None;
                self.notice(
                    termide_i18n::t().agent_notice_command_dropped(),
                    NoticeKind::Error,
                );
                true
            }
            Some(Err(mpsc::TryRecvError::Empty)) | None => false,
        }
    }
}
