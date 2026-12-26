//! The card the panel shows while it waits for an answer: a permission
//! request, the model's questions, a project command, an undo, a rewind, a
//! plan or a handoff brief.

use std::time::Instant;

use termide_agent_core::{
    shell_parts, CommandScript, Decision, Failure, Mode, PermissionAnswer, PermissionEnvelope,
    PermissionReply, PersistScope, QuestionAnswer, QuestionEnvelope, QuestionReply,
    SuggestionEnvelope, SuggestionKind, SuggestionReply,
};
use termide_core::PanelEvent;
use termide_ui::{ChoiceAction, ChoiceForm};

use crate::failure::FailureChoice;
use crate::rewind::{RewindPoint, RewindScope};
use crate::unfinished::{AfterDelegates, UnfinishedChoice};
use crate::{millis, AgentPanel, Item, NoticeKind};

/// What a card in the panel is asking: the agent's permission request, the
/// model's questions to the user, or whether a command script that came with
/// the project may run.
pub(crate) enum Pending {
    Permission {
        envelope: Box<PermissionEnvelope>,
        form: ChoiceForm,
        /// What each of the form's rows answers, in their order.
        answers: Vec<PermissionAnswer>,
        /// The second step, picking how far a lasting answer reaches: the
        /// answer picked, and the first step's form to go back to. `form`
        /// then lists the request's scopes.
        scoping: Option<Box<(PermissionAnswer, ChoiceForm)>>,
    },
    /// The model's questions, asked one card at a time; `answers` holds one
    /// slot per question, filled as they are answered, and `form` asks
    /// question `current`. `←` and `→` step between them.
    Question {
        envelope: QuestionEnvelope,
        answers: Vec<Option<QuestionAnswer>>,
        current: usize,
        form: ChoiceForm,
    },
    Command {
        script: CommandScript,
        args: String,
        form: ChoiceForm,
    },
    Undo {
        form: ChoiceForm,
    },
    /// A rewind to before `point`'s message: what to put back.
    Rewind {
        form: ChoiceForm,
        point: RewindPoint,
    },
    /// Plan mode: the agent answered, carry the plan out or keep planning?
    Plan {
        form: ChoiceForm,
        /// What each row carries the plan out in: the mode, and whether from
        /// a clean context.
        choices: Vec<(Mode, bool)>,
    },
    /// A `/handoff` brief is ready: save it to a file, or start a new session
    /// from it. The brief is kept until the choice is made.
    Handoff {
        form: ChoiceForm,
        brief: String,
    },
    /// A command the `suggest_command` tool offered. It runs only on `[Run]`,
    /// through the panel's own runner — never as a tool call the agent makes —
    /// and `[Run]` is withheld where plan mode or a `deny` rule covers the
    /// command, so the card cannot walk through the user's own rules. A goal
    /// or a loop offered by `suggest_goal` or `suggest_loop` comes the same
    /// way, and starts only on `[Start]`.
    Suggestion {
        envelope: SuggestionEnvelope,
        form: ChoiceForm,
        /// What each row of the form answers, in their order.
        answers: Vec<SuggestionReply>,
    },
    /// A run stopped on a failure: try again, wait, restart the agent, go
    /// on with another — or stop.
    Failure {
        form: ChoiceForm,
        /// What each row does, in their order.
        choices: Vec<FailureChoice>,
        failure: Failure,
        /// When the request is tried again if the card is left unanswered,
        /// Unix seconds (`[ai] on_limit = "ask_else_wait"`).
        auto_at: Option<u64>,
    },
    /// A reopened session was left with work under way: carry it on, drop
    /// it, or decide later at the pause.
    Unfinished {
        form: ChoiceForm,
        /// What each row does, in their order.
        choices: Vec<UnfinishedChoice>,
        /// What goes on once the delegates are answered for.
        after: AfterDelegates,
    },
    /// Which of the delegates left unfinished to carry on.
    PickDelegates {
        form: ChoiceForm,
        /// The `start_session` call of each row's delegate, in their order.
        calls: Vec<String>,
        after: AfterDelegates,
    },
    /// A delegated task parked at a limit that passes on its own: try it
    /// again now, keep waiting for the reset its row names, or give it up.
    DelegateLimit {
        form: ChoiceForm,
        /// The `start_session` call the parked task was handed over under.
        call: String,
    },
}

impl Pending {
    pub(crate) fn form(&self) -> &ChoiceForm {
        match self {
            Pending::Permission { form, .. }
            | Pending::Question { form, .. }
            | Pending::Command { form, .. }
            | Pending::Undo { form }
            | Pending::Rewind { form, .. }
            | Pending::Plan { form, .. }
            | Pending::Handoff { form, .. }
            | Pending::Suggestion { form, .. }
            | Pending::Failure { form, .. }
            | Pending::Unfinished { form, .. }
            | Pending::PickDelegates { form, .. } => form,
            Pending::DelegateLimit { form, .. } => form,
        }
    }

    pub(crate) fn form_mut(&mut self) -> &mut ChoiceForm {
        match self {
            Pending::Permission { form, .. }
            | Pending::Question { form, .. }
            | Pending::Command { form, .. }
            | Pending::Undo { form }
            | Pending::Rewind { form, .. }
            | Pending::Plan { form, .. }
            | Pending::Handoff { form, .. }
            | Pending::Suggestion { form, .. }
            | Pending::Failure { form, .. }
            | Pending::Unfinished { form, .. }
            | Pending::PickDelegates { form, .. } => form,
            Pending::DelegateLimit { form, .. } => form,
        }
    }
}

/// The card for question `index` of `envelope`: who asks and the topic in the
/// title, with the position among several; the question itself as the
/// detail; the choices with their descriptions, checkboxes when several can
/// be picked; a row for an answer of the user's own, and one that declines.
/// The answer given to it before, if any, shows picked; `←` steps back
/// while there is a question before, `→` on once this one is answered.
pub(crate) fn question_form(
    envelope: &QuestionEnvelope,
    index: usize,
    answers: &[Option<QuestionAnswer>],
) -> ChoiceForm {
    let t = termide_i18n::t();
    let question = &envelope.questions[index];
    let mut title = t.agent_question_title().to_string();
    if !question.header.is_empty() {
        title.push_str(&format!(": {}", question.header));
    }
    let back = index > 0;
    let forward = index + 1 < envelope.questions.len() && answers[index].is_some();
    if envelope.questions.len() > 1 {
        let left = if back { "← " } else { "" };
        let right = if forward { " →" } else { "" };
        title.push_str(&format!(
            " ({left}{}/{}{right})",
            index + 1,
            envelope.questions.len()
        ));
    }
    let (labels, descriptions) = question
        .options
        .iter()
        .map(|option| (option.label.clone(), option.description.clone()))
        .unzip();
    let mut form = ChoiceForm::new(title, labels)
        .with_detail(&question.question)
        .with_descriptions(descriptions)
        .with_custom(t.agent_question_own_answer())
        .with_cancel(t.agent_question_decline());
    if question.multi_select {
        form = form.with_multi(t.agent_question_submit());
    }
    form = form.with_steps(back, forward);
    if let Some(Some(given)) = answers.get(index) {
        let picked: Vec<usize> = given
            .chosen
            .iter()
            .filter_map(|label| question.options.iter().position(|o| &o.label == label))
            .collect();
        if let Some(custom) = &given.custom {
            form = form.with_custom_answer(custom.clone());
        }
        form = form.with_checked(&picked);
        // On the pick, or on the own answer's row when that was the answer.
        let row = match (picked.first(), &given.custom) {
            (Some(&first), _) => first,
            (None, Some(_)) => question.options.len(),
            (None, None) => 0,
        };
        form = form.with_selected(row);
    }
    form
}

/// A permission card's detail: what the agent wants to do and, for a
/// command of several parts, the parts the question is about, one a line,
/// those no rule can be recorded for marked as answered this time only.
pub(crate) fn permission_detail(request: &termide_agent_core::PermissionRequest) -> String {
    let several =
        termide_agent_core::shell_parts(&request.subject, std::path::Path::new("/")).len() > 1;
    if request.tool != "shell" || !several || request.parts.is_empty() {
        return request.subject.clone();
    }
    let once = termide_i18n::t().agent_perm_part_once();
    let parts: Vec<String> = request
        .parts
        .iter()
        .map(|part| match part.pattern {
            Some(_) => format!("• {}", part.text),
            None => format!("• {} ({once})", part.text),
        })
        .collect();
    format!("{}\n\n{}", request.subject, parts.join("\n"))
}

/// The card for a command the `suggest_command` tool offered: the command in
/// full and unmodified, why it is offered and where it would run, marked as
/// the agent's suggestion so it cannot read as one the user wrote. `[Run]` is
/// the only row that runs it; where plan mode or a `deny` rule covers the
/// command, `[Run]` and `[Edit first]` are left off and only `[Copy]` and the
/// dismiss row remain. Returns the form with the answer of each option row.
pub(crate) fn suggestion_form(
    envelope: &SuggestionEnvelope,
    cwd: &std::path::Path,
) -> (ChoiceForm, Vec<SuggestionReply>) {
    let t = termide_i18n::t();
    let mut detail = envelope.suggestion.command.clone();
    if !envelope.suggestion.why.is_empty() {
        detail.push('\n');
        detail.push_str(&t.agent_suggest_why_fmt(&envelope.suggestion.why));
    }
    detail.push('\n');
    detail.push_str(&t.agent_suggest_cwd_fmt(&cwd.display().to_string()));
    detail.push('\n');
    detail.push_str(t.agent_suggest_by_agent());
    if let Some(reason) = envelope.denied.as_ref() {
        detail.push('\n');
        detail.push_str(reason);
    }
    let mut rows: Vec<(SuggestionReply, String)> = Vec::new();
    if envelope.denied.is_none() {
        rows.push((SuggestionReply::Run, t.agent_suggest_run().to_string()));
        rows.push((SuggestionReply::Edit, t.agent_suggest_edit().to_string()));
    }
    rows.push((SuggestionReply::Copied, t.agent_suggest_copy().to_string()));
    let (answers, options): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
    let form = ChoiceForm::new(t.agent_suggest_title(), options)
        .with_detail(detail)
        .with_cancel(t.agent_suggest_dismiss());
    (form, answers)
}

/// The card for a goal or a loop the `suggest_goal` or `suggest_loop` tool
/// offered: its text in full, how often a loop runs, why it is offered, and
/// what it would replace (`replaces`, the goal or loop under way). `[Start]`
/// starts it as if the user had typed the `/goal` or `/loop` line, and
/// `[Edit first]` puts that line in the input. Plan mode and the rules do
/// not withhold `[Start]`: a goal's turns run under them like any request.
pub(crate) fn autorun_form(
    envelope: &SuggestionEnvelope,
    replaces: Option<&str>,
) -> (ChoiceForm, Vec<SuggestionReply>) {
    let t = termide_i18n::t();
    let suggestion = &envelope.suggestion;
    let mut detail = suggestion.command.clone();
    let title = match suggestion.kind {
        SuggestionKind::Loop { interval } => {
            detail.push('\n');
            detail.push_str(&match interval {
                Some(every) => t.agent_suggest_loop_every_fmt(&termide_i18n::duration(every)),
                None => t.agent_suggest_loop_back_to_back().to_string(),
            });
            t.agent_suggest_loop_title()
        }
        _ => t.agent_suggest_goal_title(),
    };
    if !suggestion.why.is_empty() {
        detail.push('\n');
        detail.push_str(&t.agent_suggest_why_fmt(&suggestion.why));
    }
    if let Some(replaced) = replaces {
        detail.push('\n');
        detail.push_str(replaced);
    }
    detail.push('\n');
    detail.push_str(t.agent_suggest_start_by_agent());
    let answers = vec![SuggestionReply::Run, SuggestionReply::Edit];
    let options = vec![
        t.agent_suggest_start().to_string(),
        t.agent_suggest_edit().to_string(),
    ];
    let form = ChoiceForm::new(title, options)
        .with_detail(detail)
        .with_cancel(t.agent_suggest_dont_start());
    (form, answers)
}

/// A delegate's card on its way between panels: from the panel that
/// delegated the task to one following it, and back when that one closes.
pub enum Card {
    Permission(Box<PermissionEnvelope>),
    Question(QuestionEnvelope),
}

impl AgentPanel {
    /// The cards set aside for the panels following the tasks they come
    /// from, each with its `start_session` call's id; taking them clears the list.
    pub fn take_cards_out(&mut self) -> Vec<(String, Card)> {
        std::mem::take(&mut self.cards_out)
    }

    /// Take `card`, handed over by another panel, to show in its turn.
    pub fn give_card(&mut self, card: Card) {
        self.cards_in.push_back(card);
    }

    /// The delegate's cards this panel holds — the one on screen and those
    /// waiting their turn — given up as the panel stops following its task,
    /// for the panel that delegated it to show.
    pub fn release_cards(&mut self) -> Vec<Card> {
        let mut cards: Vec<Card> = self.cards_in.drain(..).collect();
        let shown = match self.pending.take() {
            Some(Pending::Permission { envelope, .. }) if envelope.delegate.is_some() => {
                Some(Card::Permission(envelope))
            }
            Some(Pending::Question { envelope, .. }) if envelope.task.is_some() => {
                Some(Card::Question(envelope))
            }
            other => {
                self.pending = other;
                None
            }
        };
        if let Some(card) = shown {
            self.end_permission_wait();
            cards.insert(0, card);
        }
        cards
    }

    /// Take down a permission or question card no one waits for any more —
    /// the external agent gave the call up, the run or the delegate's task
    /// stopped — so it neither lingers nor holds up the next one. Whether one
    /// was taken down.
    pub(crate) fn drop_withdrawn_card(&mut self) -> bool {
        // The model's questions too: a delegate's are taken back when its
        // task stops.
        let withdrawn = match &self.pending {
            Some(Pending::Permission { envelope, .. }) => envelope.withdrawn.is_cancelled(),
            Some(Pending::Question { envelope, .. }) => envelope.withdrawn.is_cancelled(),
            Some(Pending::Suggestion { envelope, .. }) => envelope.withdrawn.is_cancelled(),
            _ => false,
        };
        if withdrawn {
            self.pending = None;
            self.end_permission_wait();
        }
        withdrawn
    }

    pub(crate) fn poll_permissions(&mut self) -> Vec<PanelEvent> {
        let mut events = Vec::new();
        loop {
            // The card before may have been given up just now: its prompter
            // returned before this question could be sent.
            self.drop_withdrawn_card();
            // Delegates working side by side ask at once: the next request
            // waits in the channel until the card on screen is answered.
            if self.pending.is_some() {
                break;
            }
            // A card handed here by the panel that delegated the task first,
            // then the panel's own channel.
            let handed = self
                .cards_in
                .iter()
                .position(|card| matches!(card, Card::Permission(_)));
            let envelope = match handed.and_then(|index| self.cards_in.remove(index)) {
                Some(Card::Permission(envelope)) => envelope,
                _ => {
                    let Ok(envelope) = self.permission_rx.try_recv() else {
                        break;
                    };
                    let envelope = Box::new(envelope);
                    // A panel follows the delegate that asks: the card is
                    // its to show.
                    if let Some(call) = envelope.task.clone() {
                        if crate::live::is_viewed(self.panel_id, &call) {
                            self.cards_out.push((call, Card::Permission(envelope)));
                            continue;
                        }
                    }
                    envelope
                }
            };
            if envelope.withdrawn.is_cancelled() {
                // Given up while it waited its turn.
                continue;
            }
            // The question is asked in the panel, not in an app-wide modal:
            // with several panels open a modal does not say who is asking.
            // The status line still announces it for an unfocused panel.
            let request = &envelope.request;
            // The card shows the intent in its title and what exactly the agent
            // wants to do in the detail block below. A call that names
            // nothing — no path, command or argument — has no detail.
            let has_subject = !request.subject.is_empty();
            let t = termide_i18n::t();
            let mut base = t.agent_permission_run_fmt(&request.tool);
            // A delegate's request is headed with its name, as its questions
            // are, so it never reads as the panel's own agent's.
            if let Some(delegate) = &envelope.delegate {
                base = format!("& {delegate} · {base}");
            }
            let title = if has_subject {
                format!("{base}:")
            } else {
                base.clone()
            };
            // The status line, for an unfocused panel, still names the subject.
            let status = if has_subject {
                format!("{base}: {}", request.subject)
            } else {
                base
            };
            // The answers the form offers, each with its row. The rows that
            // outlast this call name the rules they record, and show only
            // when there is one to record; "always" only where the
            // configured rules count, and neither "session" nor "always" for
            // a command too broad or too destructive to trust sight unseen.
            // When the request offers a choice of how far the rule reaches,
            // the rows name none: the second step lists them.
            let named = |label: &str| {
                if request.scopes.len() > 1 {
                    format!("{label}…")
                } else {
                    format!("{label} ({})", request.suggested_pattern)
                }
            };
            let remember = request.can_remember();
            let mut rows: Vec<(PermissionAnswer, String)> = vec![(
                PermissionAnswer::AllowOnce,
                t.agent_perm_allow_once().to_string(),
            )];
            if remember && request.can_allow_session {
                rows.push((
                    PermissionAnswer::AllowSession,
                    named(t.agent_perm_allow_session()),
                ));
            }
            if remember && request.can_persist {
                rows.push((
                    PermissionAnswer::AllowAlways,
                    named(t.agent_perm_allow_always()),
                ));
                rows.push((
                    PermissionAnswer::AllowAlwaysGlobal,
                    named(t.agent_perm_allow_always_global()),
                ));
            }
            rows.push((PermissionAnswer::Deny, t.agent_perm_deny().to_string()));
            if remember {
                rows.push((
                    PermissionAnswer::DenySession,
                    named(t.agent_perm_deny_session()),
                ));
            }
            let (answers, options): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
            let mut form = ChoiceForm::new(title, options)
                .with_custom(t.agent_perm_deny_reason())
                .with_cancel(t.agent_perm_stop());
            if has_subject {
                form = form.with_detail(permission_detail(request));
            }
            events.push(PanelEvent::Announce(status));
            self.pending = Some(Pending::Permission {
                envelope,
                form,
                answers,
                scoping: None,
            });
            self.raise_attention(true);
            // The question pauses the running call until it is answered.
            self.begin_permission_wait();
        }
        events
    }

    /// How long the running call has waited on permission answers so far.
    pub(crate) fn running_tool_wait(&self) -> u32 {
        self.transcript
            .items()
            .iter()
            .rev()
            .find_map(|item| match item {
                Item::Tool {
                    result: None,
                    waited_ms,
                    ..
                } => Some(waited_ms.unwrap_or(0)),
                _ => None,
            })
            .unwrap_or(0)
    }

    /// Show the model's questions as they arrive, one card at a time. Like a
    /// permission prompt, they pause the running call until answered.
    pub(crate) fn poll_questions(&mut self) -> Vec<PanelEvent> {
        let mut events = Vec::new();
        // Delegates working side by side ask at once: the next set waits in
        // the channel until the card on screen is answered.
        loop {
            self.drop_withdrawn_card();
            if self.pending.is_some() {
                break;
            }
            let handed = self
                .cards_in
                .iter()
                .position(|card| matches!(card, Card::Question(_)));
            let envelope = match handed.and_then(|index| self.cards_in.remove(index)) {
                Some(Card::Question(envelope)) => envelope,
                _ => {
                    let Ok(envelope) = self.question_rx.try_recv() else {
                        break;
                    };
                    if let Some(call) = envelope.task.clone() {
                        if crate::live::is_viewed(self.panel_id, &call) {
                            self.cards_out.push((call, Card::Question(envelope)));
                            continue;
                        }
                    }
                    envelope
                }
            };
            if envelope.withdrawn.is_cancelled() {
                // Given up while it waited its turn.
                continue;
            }
            if envelope.questions.is_empty() {
                let _ = envelope.reply.send(QuestionReply::Declined);
                continue;
            }
            let answers = vec![None; envelope.questions.len()];
            let form = question_form(&envelope, 0, &answers);
            events.push(PanelEvent::Announce(envelope.questions[0].question.clone()));
            self.pending = Some(Pending::Question {
                envelope,
                answers,
                current: 0,
                form,
            });
            self.raise_attention(true);
            self.begin_permission_wait();
        }
        events
    }

    /// Record the answer to the question on the card, then ask the next one
    /// (showing the answer it had, when the user came back to change an
    /// earlier one), or send them all back once the last is answered.
    pub(crate) fn answer_question(&mut self, answer: QuestionAnswer) {
        let Some(Pending::Question {
            envelope,
            mut answers,
            current,
            ..
        }) = self.pending.take()
        else {
            return;
        };
        answers[current] = Some(answer);
        let next = current + 1;
        if next < envelope.questions.len() {
            self.show_question(envelope, answers, next);
            return;
        }
        self.end_permission_wait();
        let answers = answers.into_iter().flatten().collect();
        let _ = envelope.reply.send(QuestionReply::Answered(answers));
    }

    /// `←` or `→` on a question's card: show the question before or after,
    /// with the answer it was given. The card only offers a step that leads
    /// somewhere, so the bounds are a formality.
    pub(crate) fn step_question(&mut self, forward: bool) {
        let Some(Pending::Question {
            envelope,
            answers,
            current,
            ..
        }) = self.pending.take()
        else {
            return;
        };
        let target = if forward {
            (current + 1).min(envelope.questions.len() - 1)
        } else {
            current.saturating_sub(1)
        };
        self.show_question(envelope, answers, target);
    }

    fn show_question(
        &mut self,
        envelope: QuestionEnvelope,
        answers: Vec<Option<QuestionAnswer>>,
        index: usize,
    ) {
        let form = question_form(&envelope, index, &answers);
        self.pending = Some(Pending::Question {
            envelope,
            answers,
            current: index,
            form,
        });
    }

    /// A permission question is up: the running call's wait starts counting.
    fn begin_permission_wait(&mut self) {
        let before = self.running_tool_wait();
        self.permission_wait = Some((Instant::now(), before));
        self.transcript.set_tool_wait(before, true);
    }

    /// The permission question is gone (answered, or dropped by a stop):
    /// the call's wait keeps its length and rests.
    pub(crate) fn end_permission_wait(&mut self) {
        if let Some((start, before)) = self.permission_wait.take() {
            self.transcript
                .set_tool_wait(before.saturating_add(millis(start.elapsed())), false);
        }
    }

    /// Why the card must withhold `[Run]`: plan mode runs nothing that could
    /// change something, and a `deny` rule is the user's own boundary. Parts
    /// are checked one by one, as the permission layer judges a command, so a
    /// `deny` on any part of a pipeline holds the whole card.
    fn suggestion_denied(&self, command: &str) -> Option<String> {
        let t = termide_i18n::t();
        if self.mode.get() == Mode::Plan {
            return Some(t.agent_suggest_denied_plan().to_string());
        }
        let denied = shell_parts(command, &self.cwd).iter().any(|part| {
            self.rules.evaluate("shell", &part.text) == Some(Decision::Deny)
                || self.rules.evaluate("shell", &part.resolved) == Some(Decision::Deny)
        });
        denied.then(|| t.agent_suggest_denied_rule().to_string())
    }

    /// Show a command the `suggest_command` tool offered, one card at a time;
    /// like a permission prompt it pauses the running call until answered.
    /// Calls running side by side may offer one while another card is up:
    /// it waits in the channel for its turn.
    pub(crate) fn poll_suggestions(&mut self) -> Vec<PanelEvent> {
        let mut events = Vec::new();
        loop {
            self.drop_withdrawn_card();
            if self.pending.is_some() {
                break;
            }
            let Ok(mut envelope) = self.suggestion_rx.try_recv() else {
                break;
            };
            if envelope.withdrawn.is_cancelled() {
                // Given up while it waited its turn.
                continue;
            }
            let t = termide_i18n::t();
            let (form, answers, title) = match envelope.suggestion.kind {
                SuggestionKind::Command => {
                    envelope.denied = self.suggestion_denied(&envelope.suggestion.command);
                    let (form, answers) = suggestion_form(&envelope, &self.cwd);
                    (form, answers, t.agent_suggest_title())
                }
                SuggestionKind::Goal => {
                    let replaces = self
                        .goal_task
                        .as_ref()
                        .map(|task| t.agent_suggest_replaces_goal_fmt(&task.goal));
                    let (form, answers) = autorun_form(&envelope, replaces.as_deref());
                    (form, answers, t.agent_suggest_goal_title())
                }
                SuggestionKind::Loop { .. } => {
                    let replaces = self
                        .loop_task
                        .as_ref()
                        .map(|task| t.agent_suggest_replaces_loop_fmt(&task.prompt));
                    let (form, answers) = autorun_form(&envelope, replaces.as_deref());
                    (form, answers, t.agent_suggest_loop_title())
                }
            };
            events.push(PanelEvent::Announce(title.to_string()));
            self.pending = Some(Pending::Suggestion {
                envelope,
                form,
                answers,
            });
            self.raise_attention(true);
            // The call blocks on the card, so its wait shows as a pause, as a
            // permission question's does.
            self.begin_permission_wait();
        }
        events
    }

    /// Answer the offered command. `[Run]` only says so here: the tool runs it
    /// on the agent thread through the runner in its context — the same one
    /// `$` uses — so what reaches the shell is what was on the card, and its
    /// output comes back as the call's result. `[Edit first]` puts it in the
    /// input to change before the user runs it themselves.
    pub(crate) fn answer_suggestion(
        &mut self,
        reply: SuggestionReply,
        envelope: SuggestionEnvelope,
    ) {
        let command = envelope.suggestion.command.clone();
        // The card is answered, so the call's wait rests; what follows — the
        // command running, or nothing at all — is not a wait on the user.
        self.end_permission_wait();
        if envelope.suggestion.kind != SuggestionKind::Command {
            self.answer_autorun(reply, envelope);
            return;
        }
        match reply {
            SuggestionReply::Run => {
                // The tool runs it; the panel does not run it a second time.
                let _ = envelope.reply.send(SuggestionReply::Run);
            }
            SuggestionReply::Edit => {
                let _ = envelope.reply.send(SuggestionReply::Edit);
                self.shell_mode = true;
                self.set_input(&command);
                self.show_prompt();
            }
            SuggestionReply::Copied => {
                self.copy_text(&command);
                let _ = envelope.reply.send(SuggestionReply::Copied);
            }
            SuggestionReply::Declined => {
                let _ = envelope.reply.send(SuggestionReply::Declined);
            }
        }
    }

    /// Answer an offered goal or loop. `[Start]` starts it here, as the
    /// `/goal` or `/loop` line typed would — one under way is stopped first,
    /// as `/goal stop` would — and only then lets the call return, so the
    /// agent hears of it once it is set. `[Edit first]` puts the line in the
    /// input.
    fn answer_autorun(&mut self, reply: SuggestionReply, envelope: SuggestionEnvelope) {
        let suggestion = &envelope.suggestion;
        match reply {
            SuggestionReply::Run => {
                let events = match suggestion.kind {
                    SuggestionKind::Goal => {
                        if self.goal_task.is_some() {
                            self.stop_goal();
                        }
                        self.start_goal(suggestion.command.clone(), Some(suggestion.typed()))
                    }
                    SuggestionKind::Loop { interval } => {
                        if self.loop_task.is_some() {
                            self.stop_loop();
                        }
                        // The offered prompt carries its stop condition as the
                        // typed line would.
                        let (prompt, until) = termide_agent_core::split_until(&suggestion.command);
                        self.start_loop(prompt.to_string(), interval, until.map(str::to_string))
                    }
                    SuggestionKind::Command => Vec::new(),
                };
                self.pending_events.extend(events);
                let _ = envelope.reply.send(SuggestionReply::Run);
            }
            SuggestionReply::Edit => {
                self.set_input(&suggestion.typed());
                self.show_prompt();
                let _ = envelope.reply.send(SuggestionReply::Edit);
            }
            SuggestionReply::Copied | SuggestionReply::Declined => {
                let _ = envelope.reply.send(SuggestionReply::Declined);
            }
        }
    }

    /// An answer outlasting the call, on a request that offers a choice of
    /// how far its rule reaches: turn the card to its second step, the
    /// scopes from narrow to broad with the request's preferred one
    /// selected. `false` when there is nothing to choose.
    fn ask_scope(&mut self, answer: &PermissionAnswer, row: usize) -> bool {
        let lasting = matches!(
            answer,
            PermissionAnswer::AllowSession
                | PermissionAnswer::AllowAlways
                | PermissionAnswer::AllowAlwaysGlobal
                | PermissionAnswer::DenySession
        );
        let Some(Pending::Permission {
            envelope,
            form,
            scoping,
            ..
        }) = &mut self.pending
        else {
            return false;
        };
        let request = &envelope.request;
        if !lasting || request.scopes.len() < 2 {
            return false;
        }
        let t = termide_i18n::t();
        let picked = form
            .options()
            .get(row)
            .map(|label| label.trim_end_matches('…').to_string())
            .unwrap_or_default();
        let options = request
            .scopes
            .iter()
            .map(|scope| {
                if scope == "./**" {
                    format!("{scope} ({})", t.agent_perm_scope_project())
                } else {
                    scope.clone()
                }
            })
            .collect();
        let mut step = ChoiceForm::new(
            format!("{picked} · {}", t.agent_perm_scope_title()),
            options,
        )
        .with_steps(true, false)
        .with_selected(request.preferred_scope.min(request.scopes.len() - 1));
        if !request.subject.is_empty() {
            step = step.with_detail(permission_detail(request));
        }
        let first = std::mem::replace(form, step);
        *scoping = Some(Box::new((answer.clone(), first)));
        true
    }

    /// `Esc` or `←` on the second step: back to the first.
    fn leave_scope_step(&mut self) {
        if let Some(Pending::Permission { form, scoping, .. }) = &mut self.pending {
            if let Some(step) = scoping.take() {
                *form = step.1;
            }
        }
    }

    /// Answer the outstanding question; `false` when there is none.
    pub fn answer_permission(&mut self, answer: PermissionAnswer) -> bool {
        self.answer_permission_scoped(answer, None)
    }

    /// [`Self::answer_permission`] with the scope picked on the card's
    /// second step; one the request did not offer records its suggestion.
    pub fn answer_permission_scoped(
        &mut self,
        answer: PermissionAnswer,
        scope: Option<String>,
    ) -> bool {
        let Some(Pending::Permission { envelope, .. }) = self.pending.take() else {
            return false;
        };
        // Mirror a lasting grant into the panel's own rules so rebuilding the
        // agent (undo, a model or agent switch) carries it, not just the hooks
        // on the worker thread. "Always" is also written to the configuration
        // by the persist callback, where it is on offer; "for this session"
        // lives only here. Neither is recorded where the request does not
        // offer it, so an answer cannot smuggle a grant the card withheld.
        // What a delegate is granted stays with its task, in its own hooks:
        // the panel's agent never asked for it.
        let request = &envelope.request;
        let patterns = if envelope.delegate.is_some() {
            Vec::new()
        } else {
            request.patterns_for(scope.as_deref())
        };
        for pattern in patterns {
            match answer {
                PermissionAnswer::AllowAlways | PermissionAnswer::AllowAlwaysGlobal
                    if request.can_persist =>
                {
                    self.rules.add(&request.tool, &pattern, Decision::Allow);
                }
                PermissionAnswer::AllowSession if !request.can_allow_session => {}
                PermissionAnswer::AllowAlways
                | PermissionAnswer::AllowAlwaysGlobal
                | PermissionAnswer::AllowSession => {
                    self.session_rules
                        .add(&request.tool, &pattern, Decision::Allow);
                }
                PermissionAnswer::DenySession => {
                    self.session_rules
                        .add(&request.tool, &pattern, Decision::Deny);
                }
                _ => {}
            }
        }
        self.end_permission_wait();
        let _ = envelope.reply.send(PermissionReply { answer, scope });
        true
    }

    /// In plan mode, once the agent has answered: offer to carry the plan
    /// out in the mode it was planned from (`configured` for `ask`, which
    /// would ask about every step), from a clean context or with the
    /// exploration in it, or accepting edits, or to keep planning. An
    /// external agent that follows the panel's modes is offered the same;
    /// its clean context is a new session of its own.
    pub(crate) fn offer_plan(&mut self) {
        if (self.external && !self.runtime.capabilities().follows_mode)
            || self.mode.get() != Mode::Plan
            || self.pending.is_some()
        {
            return;
        }
        // The run's closing line sits after the answer; look past it.
        let last = self
            .transcript
            .items()
            .iter()
            .rev()
            .find(|item| !matches!(item, Item::RunEnd { .. }));
        let answered = matches!(
            last,
            Some(Item::Assistant { text, error: None, .. }) if !text.trim().is_empty()
        );
        if !answered {
            return;
        }
        let t = termide_i18n::t();
        let back = self.plan_carry_mode();
        let mut rows = vec![(t.agent_plan_clean_mode_fmt(back.label()), (back, true))];
        rows.push((t.agent_plan_mode_fmt(back.label()), (back, false)));
        if back != Mode::Edit {
            rows.push((t.agent_plan_accept_edits().to_string(), (Mode::Edit, false)));
        }
        let (labels, choices): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        let form =
            ChoiceForm::new(t.agent_plan_carry_title(), labels).with_cancel(t.agent_plan_keep());
        self.pending = Some(Pending::Plan { form, choices });
    }

    /// The mode the plan card's first rows carry a plan out in.
    pub(crate) fn plan_carry_mode(&self) -> Mode {
        match self.working_mode {
            Mode::Ask | Mode::Plan => Mode::Configured,
            mode => mode,
        }
    }

    /// The plan was accepted: leave plan mode for `mode` and send the
    /// request that carries it out. From a `clean` context, the exploration
    /// is cleared first, in the log and in the agent's history alike; the
    /// commands reach the agent in order, so before the request.
    pub(crate) fn carry_out_plan(&mut self, mode: Mode, clean: bool) -> Vec<PanelEvent> {
        // The mode first: its log entry goes before the clearing, which an
        // undo of the request finds right ahead of it.
        let mut events = vec![self.set_mode(mode)];
        if clean {
            if let Some(session) = &mut self.session {
                if let Err(error) = session.append_pruned() {
                    log::warn!("agent session write failed: {error}");
                }
            }
            if self.external {
                // An external agent's history is its own: it starts a new
                // session, told the recap of what the clearing kept, which the
                // log no longer resumes past.
                if !self.rebuild_keeping_prompt() {
                    log::warn!("agent context not cleared: the agent could not restart");
                }
            } else if let Err(error) = self
                .runtime
                .update(Box::new(|agent| agent.prune_to_decisions()))
            {
                log::warn!("agent context not cleared: {error:?}");
            }
            // Known again with the next reply, as after a session switch.
            self.meter.forget_context();
        }
        let request = self
            .runtime_config
            .plan_prompt
            .request(clean)
            .trim()
            .to_string();
        if request.is_empty() {
            self.notice(
                termide_i18n::t().agent_notice_plan_no_request(),
                NoticeKind::Warn,
            );
        } else {
            events.extend(self.send(request));
        }
        events.push(PanelEvent::NeedsRedraw);
        events
    }

    /// Turn what the card reported into an answer. For a permission,
    /// `Cancelled` denies and stops the run: the user wants out, not just a
    /// "no" to this one call; for the model's question it declines and stops
    /// the run alike. For a command script, the rows are run once,
    /// run for the session, run always (a rule is written) and don't run.
    /// `false` for `NotHandled`.
    pub(crate) fn apply_form_action(&mut self, action: ChoiceAction) -> bool {
        match (&self.pending, action) {
            (_, ChoiceAction::Handled) => {}
            (_, ChoiceAction::NotHandled) => return false,
            (
                Some(Pending::Permission {
                    envelope,
                    scoping: Some(step),
                    ..
                }),
                ChoiceAction::Chosen(index),
            ) => {
                let scope = envelope.request.scopes.get(index).cloned();
                let answer = step.0.clone();
                self.answer_permission_scoped(answer, scope);
            }
            // Back from the second step to the first.
            (
                Some(Pending::Permission {
                    scoping: Some(_), ..
                }),
                ChoiceAction::Cancelled | ChoiceAction::Back | ChoiceAction::Custom(_),
            ) => self.leave_scope_step(),
            (Some(Pending::Permission { answers, .. }), ChoiceAction::Chosen(index)) => {
                let answer = answers
                    .get(index)
                    .cloned()
                    .unwrap_or(PermissionAnswer::Deny);
                if !self.ask_scope(&answer, index) {
                    self.answer_permission(answer);
                }
            }
            (Some(Pending::Permission { .. }), ChoiceAction::Custom(reason)) => {
                self.answer_permission(PermissionAnswer::DenyWithReason(reason));
            }
            (Some(Pending::Permission { .. }), ChoiceAction::Cancelled) => {
                self.answer_permission(PermissionAnswer::Deny);
                self.abort();
            }
            (Some(Pending::Question { form, .. }), ChoiceAction::Chosen(index)) => {
                let chosen = form.options().get(index).cloned().into_iter().collect();
                self.answer_question(QuestionAnswer {
                    chosen,
                    custom: None,
                });
            }
            (Some(Pending::Question { .. }), ChoiceAction::Custom(text)) => {
                self.answer_question(QuestionAnswer {
                    chosen: Vec::new(),
                    custom: Some(text),
                });
            }
            (Some(Pending::Question { form, .. }), ChoiceAction::Submitted { chosen, custom }) => {
                let options = form.options();
                let chosen = chosen
                    .iter()
                    .filter_map(|&index| options.get(index).cloned())
                    .collect();
                self.answer_question(QuestionAnswer { chosen, custom });
            }
            // Declining stops the run, as it does for a permission: the user
            // takes over and says what they want in their own message.
            (Some(Pending::Question { .. }), ChoiceAction::Cancelled) => {
                if let Some(Pending::Question { envelope, .. }) = self.pending.take() {
                    self.end_permission_wait();
                    let _ = envelope.reply.send(QuestionReply::Declined);
                }
                self.abort();
            }
            (Some(Pending::Question { .. }), ChoiceAction::Back) => self.step_question(false),
            (Some(Pending::Question { .. }), ChoiceAction::Forward) => self.step_question(true),
            // The delegates checked go on, the rest keep their rows.
            (Some(Pending::PickDelegates { .. }), ChoiceAction::Submitted { chosen, .. }) => {
                if let Some(Pending::PickDelegates { calls, after, .. }) = self.pending.take() {
                    let picked: Vec<String> = chosen
                        .iter()
                        .filter_map(|&index| calls.get(index).cloned())
                        .collect();
                    self.carry_on_picked(&picked, after);
                }
            }
            // None picked: they wait, and so does work left at a pause. A
            // request asked to go again goes.
            (Some(Pending::PickDelegates { after, .. }), ChoiceAction::Cancelled) => {
                let after = *after;
                self.pending = None;
                if after != AfterDelegates::Resume {
                    self.go_on_after_delegates(after);
                }
            }
            (
                Some(Pending::PickDelegates { .. }),
                ChoiceAction::Chosen(_) | ChoiceAction::Custom(_),
            ) => {}
            // Only a question's card lets several rows be picked, or steps.
            (_, ChoiceAction::Submitted { .. } | ChoiceAction::Back | ChoiceAction::Forward) => {}
            (Some(Pending::Command { .. }), ChoiceAction::Chosen(index)) => {
                let Some(Pending::Command { script, args, .. }) = self.pending.take() else {
                    return true;
                };
                match index {
                    1 => {
                        self.allowed_commands.insert(script.name.clone());
                    }
                    2 => {
                        self.rules.add("command", &script.name, Decision::Allow);
                        if let Some(persist) = &self.runtime_config.persist_rule {
                            persist(
                                "command",
                                &script.name,
                                Decision::Allow,
                                PersistScope::Project,
                            );
                        }
                    }
                    3 => return true,
                    _ => {}
                }
                self.start_command(script, args);
            }
            (Some(Pending::Command { .. }), ChoiceAction::Cancelled | ChoiceAction::Custom(_)) => {
                self.pending = None;
            }
            (Some(Pending::Undo { .. }), ChoiceAction::Chosen(_)) => {
                self.pending = None;
                let events = self.perform_undo();
                self.pending_events.extend(events);
            }
            (Some(Pending::Undo { .. }), ChoiceAction::Cancelled | ChoiceAction::Custom(_)) => {
                self.pending = None;
            }
            (Some(Pending::Rewind { .. }), ChoiceAction::Chosen(index)) => {
                let Some(Pending::Rewind { point, .. }) = self.pending.take() else {
                    return true;
                };
                let events = self.rewind(&point, RewindScope::of_choice(index));
                self.pending_events.extend(events);
            }
            (Some(Pending::Rewind { .. }), ChoiceAction::Cancelled | ChoiceAction::Custom(_)) => {
                self.pending = None;
            }
            (Some(Pending::Plan { choices, .. }), ChoiceAction::Chosen(index)) => {
                let (mode, clean) = choices
                    .get(index)
                    .copied()
                    .unwrap_or((self.plan_carry_mode(), false));
                self.pending = None;
                let events = self.carry_out_plan(mode, clean);
                self.pending_events.extend(events);
            }
            (Some(Pending::Plan { .. }), ChoiceAction::Cancelled | ChoiceAction::Custom(_)) => {
                self.pending = None;
            }
            (Some(Pending::Handoff { .. }), ChoiceAction::Chosen(index)) => {
                let brief = match self.pending.take() {
                    Some(Pending::Handoff { brief, .. }) => brief,
                    _ => return true,
                };
                if index == 0 {
                    self.save_handoff(&brief);
                } else {
                    let events = self.handoff_to_new_session(brief);
                    self.pending_events.extend(events);
                }
            }
            (Some(Pending::Handoff { .. }), ChoiceAction::Cancelled | ChoiceAction::Custom(_)) => {
                self.pending = None;
            }
            (Some(Pending::Suggestion { .. }), ChoiceAction::Chosen(index)) => {
                let Some(Pending::Suggestion {
                    envelope, answers, ..
                }) = self.pending.take()
                else {
                    return true;
                };
                let reply = answers
                    .into_iter()
                    .nth(index)
                    .unwrap_or(SuggestionReply::Declined);
                self.answer_suggestion(reply, envelope);
            }
            (
                Some(Pending::Suggestion { .. }),
                ChoiceAction::Cancelled | ChoiceAction::Custom(_),
            ) => {
                // Esc or the dismiss row declines: the command does not run,
                // and the tool is told.
                if let Some(Pending::Suggestion { envelope, .. }) = self.pending.take() {
                    self.end_permission_wait();
                    let _ = envelope.reply.send(SuggestionReply::Declined);
                }
            }
            (Some(Pending::Failure { choices, .. }), ChoiceAction::Chosen(index))
                if choices.get(index) == Some(&FailureChoice::Connection) =>
            {
                // The card stays up under the picker: a pick tries the
                // request again on that connection, a cancel leaves it be.
                self.switch.set_retry(true);
                let events = self.connection_picker();
                self.pending_events.extend(events);
            }
            (Some(Pending::Failure { .. }), ChoiceAction::Chosen(index)) => {
                let Some(Pending::Failure {
                    choices, failure, ..
                }) = self.pending.take()
                else {
                    return true;
                };
                match choices.get(index) {
                    Some(&choice) => {
                        let events = self.choose_after_failure(choice, failure);
                        self.pending_events.extend(events);
                    }
                    None => self.give_up_after_failure(),
                }
            }
            (Some(Pending::Failure { .. }), ChoiceAction::Cancelled | ChoiceAction::Custom(_)) => {
                self.pending = None;
                self.give_up_after_failure();
            }
            (Some(Pending::Unfinished { choices, after, .. }), ChoiceAction::Chosen(index)) => {
                let (choice, after) = (choices.get(index).copied(), *after);
                self.pending = None;
                if let Some(choice) = choice {
                    self.choose_unfinished(choice, after);
                }
            }
            // Later: the pause stays, with `/continue`, `[▶]` and `[■]`, and
            // so do the rows of the delegates left unfinished; a request
            // asked to go again goes.
            (
                Some(Pending::Unfinished { after, .. }),
                ChoiceAction::Cancelled | ChoiceAction::Custom(_),
            ) => {
                let after = *after;
                self.pending = None;
                if after != AfterDelegates::Resume {
                    self.go_on_after_delegates(after);
                }
            }
            // A parked delegate: the first row sends it again now, the second
            // gives its task up; leaving the card lets it wait out its limit,
            // which is what its row already says it will do.
            (Some(Pending::DelegateLimit { call, .. }), ChoiceAction::Chosen(0)) => {
                let call = call.clone();
                self.pending = None;
                self.try_parked_now(&call);
            }
            (Some(Pending::DelegateLimit { call, .. }), ChoiceAction::Chosen(_)) => {
                let call = call.clone();
                self.pending = None;
                self.give_up_parked(&call);
            }
            (Some(Pending::DelegateLimit { .. }), ChoiceAction::Cancelled) => {
                self.pending = None;
            }
            // Dismissed by `Esc`: the task keeps waiting, and is not asked
            // about again until it is parked at a later try.
            (Some(Pending::DelegateLimit { .. }), ChoiceAction::Custom(_)) => {
                self.pending = None;
            }
            (None, _) => {}
        }
        true
    }
}
