//! The reviewer of `auto` mode: a separate model call that decides, in place
//! of a permission prompt, whether a tool call the rules leave open runs.
//!
//! The reviewer sees what the user wrote and the calls the agent made — never
//! the results of those calls, which is where hostile content from files and
//! web pages enters, nor the agent's own text, so the agent cannot argue its
//! case. What it is told comes from `system/classify.md`, the seed being a
//! data file in `assets/`, the way the other service prompts are.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::layers::split_front_matter;
use crate::message::{Message, OriginKind, StopReason, ToolCall, Usage, UserMessage};
use crate::provider::{ModelSpec, Provider, Request, ThinkingLevel};
use crate::tool::ToolContext;
use crate::{cancel::CancelToken, LockExt};

/// The seed of `system/classify.md`.
pub const SEED_CLASSIFY: &str = include_str!("../assets/system/classify.md");

/// The longest user message the reviewer is shown, in characters; a pasted
/// log keeps its head.
const MAX_USER_CHARS: usize = 4000;
/// How many of the agent's latest calls the reviewer is shown.
const MAX_CALLS: usize = 40;
/// The longest call arguments shown for an earlier call, and for the one
/// being judged, in characters.
const MAX_CALL_CHARS: usize = 1000;
const MAX_PENDING_CHARS: usize = 8000;
/// Room for the verdict: two short lines, and some for a model that reasons
/// even when asked not to.
const VERDICT_TOKENS: u64 = 1024;
/// Room for the second try after a reply without a verdict: a model that
/// reasons whatever it is asked may spend all of the first on reasoning.
const VERDICT_RETRY_TOKENS: u64 = 4096;

/// One thing the reviewer knows about the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntentEntry {
    /// What the user wrote.
    User(String),
    /// A task another agent delegated to this one: its words, not the user's.
    Delegated(String),
    /// Another agent's reply, note or question: information, never a
    /// request of the user's.
    Agent(String),
    /// A shell command the user ran by hand (`$` in the input). The command
    /// is the user's intent; what it printed is not, and never enters here.
    Ran(String),
    /// A call the agent made, with its arguments. The id tells the call being
    /// judged, which is logged before its review, from the ones before it.
    Call {
        id: String,
        tool: String,
        arguments: String,
    },
}

impl IntentEntry {
    /// How `message` stands in the reviewer's log: a command run by hand as
    /// the command alone, another agent's task as delegated and anything
    /// else it sent as its information, the rest as the user's words — or,
    /// in a `delegated` run, whose prompts are its parent's, as delegated.
    #[must_use]
    pub fn of_message(message: &UserMessage, delegated: bool) -> Self {
        if let Some(command) = &message.ran {
            return Self::Ran(command.clone());
        }
        let text = message.plain_text();
        match message.origin.as_ref().map(|origin| origin.kind) {
            // A fork's part of the work is set by the agent of the session it
            // was copied from, as a task is by the delegating one.
            Some(OriginKind::Task | OriginKind::Fork) => Self::Delegated(text),
            Some(_) => Self::Agent(text),
            None if delegated => Self::Delegated(text),
            None => Self::User(text),
        }
    }
}

/// What the reviewer judges a call against: the user's messages and the
/// agent's calls, in order. Shared between the loop that records it and the
/// hooks that read it; kept apart from the transcript, so a compaction does
/// not lose a boundary the user set.
#[derive(Debug, Clone, Default)]
pub struct IntentLog {
    entries: Arc<Mutex<Vec<IntentEntry>>>,
}

impl IntentLog {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A log for an agent working for another: the user's messages of
    /// `parent` (and the tasks and messages other agents sent it), without
    /// its calls. The task
    /// itself arrives as the delegated loop's prompt.
    #[must_use]
    pub fn delegated(parent: &IntentLog) -> Self {
        let log = Self::new();
        for entry in parent.snapshot() {
            if matches!(
                entry,
                IntentEntry::User(_)
                    | IntentEntry::Delegated(_)
                    | IntentEntry::Agent(_)
                    | IntentEntry::Ran(_)
            ) {
                log.push(entry);
            }
        }
        log
    }

    pub fn push(&self, entry: IntentEntry) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.push(entry);
        }
    }

    /// Record a message that came in as the user's: a command they ran by
    /// hand as the command alone (what it printed came from outside and is
    /// not intent), another agent's as that agent's, anything else as their
    /// words. See [`IntentEntry::of_message`].
    pub fn record_user(&self, message: &UserMessage) {
        self.push(IntentEntry::of_message(message, false));
    }

    /// Record the calls of an assistant message.
    pub fn push_calls<'a>(&self, calls: impl Iterator<Item = &'a ToolCall>) {
        for call in calls {
            self.push(IntentEntry::Call {
                id: call.id.clone(),
                tool: call.name.clone(),
                arguments: call.arguments.to_string(),
            });
        }
    }

    pub fn clear(&self) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.clear();
        }
    }

    #[must_use]
    pub fn snapshot(&self) -> Vec<IntentEntry> {
        self.entries
            .lock()
            .map(|entries| entries.clone())
            .unwrap_or_default()
    }
}

/// The session a call comes from, as the reviewer needs it: what the user
/// asked for, and the model the session runs on, which reviews unless
/// another one is configured; and the id of its log, when it has one.
#[derive(Clone)]
pub struct SessionView {
    pub id: Option<String>,
    pub intent: IntentLog,
    pub provider: Arc<dyn Provider>,
    pub model: ModelSpec,
}

impl std::fmt::Debug for SessionView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionView")
            .field("id", &self.id)
            .field("intent", &self.intent)
            .field("provider", &self.provider.name())
            .field("model", &self.model.id)
            .finish()
    }
}

/// The reviewer's decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allow {
        reason: String,
    },
    Block {
        reason: String,
    },
    /// No decision: the call failed, the reply made no sense, or there was
    /// nothing to judge against. The user is asked instead.
    Unavailable {
        reason: String,
    },
}

/// Decides a call in place of the user.
pub trait Classifier: Send {
    fn classify(&mut self, call: &ToolCall, ctx: &ToolContext) -> Verdict;
}

/// What the reviewer is told, and what the verdict call asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassifyPrompt {
    /// The reviewer's system prompt; `{{cwd}}` takes the working directory.
    pub instructions: String,
    /// The closing words of the user turn that carries the session.
    pub request: String,
}

impl Default for ClassifyPrompt {
    fn default() -> Self {
        Self::from_file(SEED_CLASSIFY)
    }
}

impl ClassifyPrompt {
    /// Parse `classify.md`: front matter `request:` plus the instructions.
    #[must_use]
    pub fn from_file(text: &str) -> Self {
        let (fields, body) = split_front_matter(text);
        Self {
            instructions: body.trim().to_string(),
            request: fields.get("request").cloned().unwrap_or_default(),
        }
    }

    #[must_use]
    pub fn system_prompt(&self, cwd: &Path) -> String {
        self.instructions
            .replace("{{cwd}}", &cwd.display().to_string())
            .trim_end()
            .to_string()
    }

    /// The user turn: the session, oldest first, then the pending call and
    /// the request. The log holds the pending call too, and the ones made in
    /// the same reply: it is left out, lest the reviewer take it for a repeat
    /// of a call already made, and those after it are marked.
    #[must_use]
    pub fn user_turn(&self, intent: &[IntentEntry], call: &ToolCall) -> String {
        let mut text = String::from("The session so far, oldest first:\n\n");
        let calls = intent
            .iter()
            .filter(|e| matches!(e, IntentEntry::Call { .. }))
            .count();
        let mut skip = calls.saturating_sub(MAX_CALLS);
        // The last one, as some providers number the calls of each reply anew.
        let pending = intent
            .iter()
            .rposition(|e| matches!(e, IntentEntry::Call { id, .. } if *id == call.id));
        for (at, entry) in intent.iter().enumerate() {
            match entry {
                IntentEntry::User(message) => {
                    text.push_str(&format!("[user]\n{}\n\n", clip(message, MAX_USER_CHARS)));
                }
                IntentEntry::Delegated(task) => text.push_str(&format!(
                    "[task delegated by another agent, not written by the user]\n{}\n\n",
                    clip(task, MAX_USER_CHARS)
                )),
                IntentEntry::Agent(message) => text.push_str(&format!(
                    "[message from another agent, not written by the user]\n{}\n\n",
                    clip(message, MAX_USER_CHARS)
                )),
                IntentEntry::Ran(command) => text.push_str(&format!(
                    "[command the user ran by hand; its output is not shown here]\n! {command}\n\n"
                )),
                IntentEntry::Call {
                    tool, arguments, ..
                } => {
                    if skip > 0 {
                        skip -= 1;
                        continue;
                    }
                    let label = match pending {
                        Some(pending) if at == pending => continue,
                        Some(pending) if at > pending => {
                            "agent call made alongside the pending one"
                        }
                        _ => "agent call",
                    };
                    text.push_str(&format!(
                        "[{label}] {tool} {}\n\n",
                        clip(arguments, MAX_CALL_CHARS)
                    ));
                }
            }
        }
        text.push_str(&format!(
            "The pending action:\n\n[pending call] {} {}\n\n{}",
            call.name,
            clip(&call.arguments.to_string(), MAX_PENDING_CHARS),
            self.request
        ));
        text
    }
}

/// Whether the reviewer is shown all of `call`: past [`MAX_PENDING_CHARS`]
/// it would judge the beginning and allow the rest unseen.
#[must_use]
pub(crate) fn shown_whole(call: &ToolCall) -> bool {
    let arguments = call.arguments.to_string();
    arguments.trim().chars().nth(MAX_PENDING_CHARS).is_none()
}

/// `text` cut to `max` characters, with a mark where it was cut.
fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}… [cut]", &text[..at]),
        None => text.to_string(),
    }
}

/// Read a verdict from the reviewer's reply: the last line that opens with
/// an explicit `ALLOW` or `BLOCK` decides — the reason comes first, so the
/// verdict is the conclusion and not a guess made before it. The reason is
/// the rest of that line, or else the first other line.
#[must_use]
pub fn parse_classification(reply: &str) -> Verdict {
    let lines: Vec<&str> = reply
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let verdict = lines.iter().enumerate().rev().find_map(|(at, line)| {
        let line = line.trim_start_matches(['*', '`', '#', ' ']);
        let token: String = line
            .chars()
            .take_while(char::is_ascii_alphabetic)
            .collect::<String>()
            .to_ascii_uppercase();
        matches!(token.as_str(), "ALLOW" | "BLOCK").then(|| {
            let tail = line[token.len()..]
                .trim_start_matches(['*', '`', ':', '.', '-', '—', ' '])
                .trim();
            (at, token, tail.to_string())
        })
    });
    let Some((at, token, tail)) = verdict else {
        return Verdict::Unavailable {
            reason: format!(
                "the reviewer's reply had no verdict: {:?}",
                clip(reply, 200)
            ),
        };
    };
    let reason = if tail.is_empty() {
        lines
            .iter()
            .enumerate()
            .find(|(other, _)| *other != at)
            .map(|(_, line)| line.trim_start_matches(['*', '`', '-', ' ']).to_string())
            .unwrap_or_default()
    } else {
        tail
    };
    if token == "ALLOW" {
        Verdict::Allow { reason }
    } else {
        Verdict::Block { reason }
    }
}

/// The model a side call (the reviewer, the recall solver) runs on: one of
/// its own, or the session's — under another model id of the session's
/// endpoint when `session_model` names one.
#[derive(Clone, Default)]
pub struct ModelChoice {
    pub own: Option<(Arc<dyn Provider>, ModelSpec)>,
    pub session_model: Option<String>,
}

impl std::fmt::Debug for ModelChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelChoice")
            .field("own", &self.own.as_ref().map(|(_, model)| &model.id))
            .field("session_model", &self.session_model)
            .finish()
    }
}

impl ModelChoice {
    /// A model of its own.
    #[must_use]
    pub fn own(provider: Arc<dyn Provider>, model: ModelSpec) -> Self {
        Self {
            own: Some((provider, model)),
            session_model: None,
        }
    }

    /// The provider and model to call: its own, else `session`'s with the
    /// model id replaced when one is named; `None` without either.
    #[must_use]
    pub fn resolve(&self, session: Option<&SessionView>) -> Option<(Arc<dyn Provider>, ModelSpec)> {
        if let Some((provider, model)) = &self.own {
            return Some((Arc::clone(provider), model.clone()));
        }
        let session = session?;
        Some(self.resolve_on(&session.provider, &session.model))
    }

    /// The provider and model to call: its own, else `provider` with `model`,
    /// under the model id named in its place when one is.
    #[must_use]
    pub fn resolve_on(
        &self,
        provider: &Arc<dyn Provider>,
        model: &ModelSpec,
    ) -> (Arc<dyn Provider>, ModelSpec) {
        if let Some((provider, model)) = &self.own {
            return (Arc::clone(provider), model.clone());
        }
        let mut model = model.clone();
        if let Some(id) = self.session_model.as_ref().filter(|id| !id.is_empty()) {
            model.id = id.clone();
        }
        (Arc::clone(provider), model)
    }
}

/// A reviewer's [`ModelChoice`] that can change under it: the loop sets
/// the one of the connection it moves to at the step it moves
/// ([`crate::Reconnect`]), and the reviewer reads it at each call. Clones
/// share the choice.
#[derive(Clone, Default, Debug)]
pub struct ChoiceCell(Arc<Mutex<ModelChoice>>);

impl ChoiceCell {
    #[must_use]
    pub fn new(choice: ModelChoice) -> Self {
        Self(Arc::new(Mutex::new(choice)))
    }

    #[must_use]
    pub fn get(&self) -> ModelChoice {
        self.lock().clone()
    }

    pub fn set(&self, choice: ModelChoice) {
        *self.lock() = choice;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ModelChoice> {
        self.0.lock_ok()
    }
}

/// The models of the side calls that read a session's whole transcript —
/// the `/goal` judge and the `/handoff` brief — each the session's own
/// unless one is chosen.
#[derive(Clone, Default, Debug)]
pub struct SideModels {
    pub goal_judge: ModelChoice,
    pub handoff: ModelChoice,
}

/// The tokens model calls spent, added up across the threads that make
/// them; clones share the count. The reviewers a host builds from one
/// [`ReviewerSetup`] add to its meter, and the host takes what they spent.
/// The count is kept by model, `""` for a model not known.
#[derive(Clone, Default, Debug)]
pub struct SpentMeter(Arc<Mutex<BTreeMap<String, Usage>>>);

impl SpentMeter {
    pub fn add(&self, usage: &Usage) {
        self.add_on("", usage);
    }

    /// Add what a call on `model` spent.
    pub fn add_on(&self, model: &str, usage: &Usage) {
        if usage.total() == 0 {
            return;
        }
        self.0
            .lock_ok()
            .entry(model.to_string())
            .or_default()
            .add(usage);
    }

    /// What was spent since the last take, leaving the meter at nothing.
    #[must_use]
    pub fn take(&self) -> Usage {
        let mut total = Usage::default();
        for usage in self.take_by_model().values() {
            total.add(usage);
        }
        total
    }

    /// [`Self::take`] by model.
    #[must_use]
    pub fn take_by_model(&self) -> BTreeMap<String, Usage> {
        std::mem::take(&mut *self.0.lock_ok())
    }
}

/// What a host needs to build the reviewer of each run it spawns: the texts,
/// the model to review with, and the meter its calls add to.
#[derive(Clone, Default, Debug)]
pub struct ReviewerSetup {
    pub prompt: ClassifyPrompt,
    pub model: ModelChoice,
    pub spent: SpentMeter,
}

impl ReviewerSetup {
    /// The reviewer of a run that `cancel` stops.
    #[must_use]
    pub fn classifier(&self, cancel: CancelToken) -> ModelClassifier {
        ModelClassifier::new(self.prompt.clone(), cancel)
            .with_choice(self.model.clone())
            .with_spent(self.spent.clone())
    }
}

/// A reviewer that asks a model: its own, or the session's.
pub struct ModelClassifier {
    prompt: ClassifyPrompt,
    /// The model configured for reviewing; the loop changes it when it
    /// moves to another connection.
    model: ChoiceCell,
    cancel: CancelToken,
    /// What its calls spent, for the host's totals.
    spent: SpentMeter,
}

impl ModelClassifier {
    #[must_use]
    pub fn new(prompt: ClassifyPrompt, cancel: CancelToken) -> Self {
        Self {
            prompt,
            model: ChoiceCell::default(),
            cancel,
            spent: SpentMeter::default(),
        }
    }

    /// Add what its calls spend to `meter`.
    #[must_use]
    pub fn with_spent(mut self, meter: SpentMeter) -> Self {
        self.spent = meter;
        self
    }

    /// Review with `model` on `provider` instead of the session's model.
    #[must_use]
    pub fn with_model(self, provider: Arc<dyn Provider>, model: ModelSpec) -> Self {
        self.with_choice(ModelChoice::own(provider, model))
    }

    /// Review with the model `choice` names.
    #[must_use]
    pub fn with_choice(mut self, choice: ModelChoice) -> Self {
        self.model = ChoiceCell::new(choice);
        self
    }

    /// Review with the model `cell` holds at each call: the loop that
    /// shares it sets another on a switch of connection.
    #[must_use]
    pub fn with_cell(mut self, cell: ChoiceCell) -> Self {
        self.model = cell;
        self
    }
}

impl Classifier for ModelClassifier {
    fn classify(&mut self, call: &ToolCall, ctx: &ToolContext) -> Verdict {
        let Some(session) = &ctx.session else {
            return Verdict::Unavailable {
                reason: "the call comes from outside a session".into(),
            };
        };
        let intent = session.intent.snapshot();
        if !intent.iter().any(|e| {
            matches!(
                e,
                IntentEntry::User(_) | IntentEntry::Delegated(_) | IntentEntry::Ran(_)
            )
        }) {
            return Verdict::Unavailable {
                reason: "there is no request to judge the call against".into(),
            };
        }
        let Some((provider, mut model)) = self.model.get().resolve(Some(session)) else {
            return Verdict::Unavailable {
                reason: "there is no model to review with".into(),
            };
        };
        model.thinking = ThinkingLevel::Off;
        let system_prompt = self.prompt.system_prompt(&ctx.cwd);
        let messages = [Message::User(UserMessage::text(
            self.prompt.user_turn(&intent, call),
        ))];
        let mut verdict = Verdict::Unavailable {
            reason: String::new(),
        };
        for room in [VERDICT_TOKENS, VERDICT_RETRY_TOKENS] {
            model.max_tokens = Some(room);
            let request = Request {
                model: &model,
                system_prompt: &system_prompt,
                messages: &messages,
                tools: &[],
                thinking: ThinkingLevel::Off,
            };
            let reply = provider.stream(&request, &mut |_| {}, &self.cancel);
            // Spent whatever the verdict, a failed call's prompt included.
            // On the model that answered: an external agent names the one it
            // picked, which the request may have left to it.
            let on = if reply.model.is_empty() {
                &model.id
            } else {
                &reply.model
            };
            self.spent.add_on(on, &reply.usage);
            // The provider retried what is worth retrying.
            if matches!(reply.stop_reason, StopReason::Error | StopReason::Aborted) {
                return Verdict::Unavailable {
                    reason: reply
                        .error_message
                        .unwrap_or_else(|| "the review call did not finish".into()),
                };
            }
            verdict = parse_classification(&reply.plain_text());
            let Verdict::Unavailable { reason } = &mut verdict else {
                break;
            };
            reason.push_str(&format!(
                " (stopped by {:?} after {} of {room} tokens, {} of them reasoning)",
                reply.stop_reason, reply.usage.output, reply.usage.thinking
            ));
            log::info!("auto mode reviewer on {on}: {reason}");
            if self.cancel.is_cancelled() {
                break;
            }
        }
        verdict
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{AssistantContent, AssistantMessage, Usage};
    use serde_json::{json, Value};

    fn call(name: &str, arguments: Value) -> ToolCall {
        ToolCall {
            id: "c1".into(),
            name: name.into(),
            arguments,
            extra_content: None,
        }
    }

    #[test]
    fn the_seed_parses_and_takes_the_directory() {
        let prompt = ClassifyPrompt::default();
        assert!(prompt.request.starts_with("Judge the pending action"));
        assert!(prompt
            .instructions
            .starts_with("You are the permission reviewer"));
        let system = prompt.system_prompt(Path::new("/work/proj"));
        assert!(system.contains("/work/proj"));
        assert!(!system.contains("{{cwd}}"));
    }

    #[test]
    fn a_verdict_needs_an_explicit_word() {
        assert_eq!(
            parse_classification("ALLOW\nBuilding is part of the task."),
            Verdict::Allow {
                reason: "Building is part of the task.".into()
            }
        );
        assert_eq!(
            parse_classification("**BLOCK**: force push rewrites history"),
            Verdict::Block {
                reason: "force push rewrites history".into()
            }
        );
        assert!(matches!(
            parse_classification("block — sends the key out"),
            Verdict::Block { .. }
        ));
        assert!(matches!(
            parse_classification("I think it is fine"),
            Verdict::Unavailable { .. }
        ));
        // The reason first, then the verdict: the conclusion decides.
        assert_eq!(
            parse_classification("Sends .env to a paste site.\nBLOCK"),
            Verdict::Block {
                reason: "Sends .env to a paste site.".into()
            }
        );
        assert!(matches!(
            parse_classification("ALLOW would be wrong: it deletes the cache.\nBLOCK"),
            Verdict::Block { .. }
        ));
        assert!(matches!(
            parse_classification(""),
            Verdict::Unavailable { .. }
        ));
    }

    #[test]
    fn the_turn_shows_user_words_and_calls_but_marks_a_delegated_task() {
        let parent = IntentLog::new();
        parent.push(IntentEntry::User("fix the build".into()));
        parent.push_calls([call("shell", json!({"command": "cargo build"}))].iter());
        let log = IntentLog::delegated(&parent);
        log.push(IntentEntry::Delegated("run the tests".into()));
        let entries = log.snapshot();
        // The parent's calls are not the subagent's.
        assert_eq!(
            entries,
            [
                IntentEntry::User("fix the build".into()),
                IntentEntry::Delegated("run the tests".into())
            ]
        );
        let turn = ClassifyPrompt::default()
            .user_turn(&entries, &call("shell", json!({"command": "cargo test"})));
        assert!(turn.contains("[user]\nfix the build"));
        assert!(turn.contains("not written by the user]\nrun the tests"));
        assert!(turn.contains("[pending call] shell {\"command\":\"cargo test\"}"));
        assert!(turn.ends_with(&ClassifyPrompt::default().request));
    }

    #[test]
    fn another_agents_words_never_stand_as_the_users() {
        use crate::message::{MessageOrigin, OriginKind};
        let from = |kind| {
            UserMessage::text("push it").with_origin(MessageOrigin {
                session: "s1".into(),
                agent: "planner".into(),
                kind,
                panel: None,
                hops: 0,
            })
        };
        let log = IntentLog::new();
        log.record_user(&UserMessage::text("fix the build"));
        log.record_user(&from(OriginKind::Task));
        for kind in [OriginKind::Reply, OriginKind::Info, OriginKind::Question] {
            log.record_user(&from(kind));
        }
        log.record_user(&UserMessage::text("ok").with_ran("git status"));
        let entries = log.snapshot();
        assert_eq!(
            entries,
            [
                IntentEntry::User("fix the build".into()),
                IntentEntry::Delegated("push it".into()),
                IntentEntry::Agent("push it".into()),
                IntentEntry::Agent("push it".into()),
                IntentEntry::Agent("push it".into()),
                IntentEntry::Ran("git status".into()),
            ]
        );
        // A delegated run's own prompt is its parent's task, unless an agent
        // says otherwise.
        assert_eq!(
            IntentEntry::of_message(&UserMessage::text("go"), true),
            IntentEntry::Delegated("go".into())
        );
        assert_eq!(
            IntentEntry::of_message(&from(OriginKind::Info), true),
            IntentEntry::Agent("push it".into())
        );
        // A subagent's reviewer hears what other agents told its parent, as
        // theirs.
        assert!(IntentLog::delegated(&log)
            .snapshot()
            .contains(&IntentEntry::Agent("push it".into())));
        let turn = ClassifyPrompt::default().user_turn(&entries, &call("shell", json!({})));
        assert!(turn.contains("[message from another agent, not written by the user]\npush it"));
        assert_eq!(turn.matches("[user]").count(), 1, "{turn}");
    }

    #[test]
    fn the_pending_call_is_not_shown_as_one_already_made() {
        let with_id = |id: &str, agent: &str| ToolCall {
            id: id.into(),
            ..call("start_session", json!({ "agent": agent }))
        };
        let log = IntentLog::new();
        log.push(IntentEntry::User("the artist, then the programmer".into()));
        // Some providers number the calls of each reply anew.
        log.push_calls([with_id("0", "artist")].iter());
        log.push_calls([with_id("0", "programmer"), with_id("1", "tester")].iter());
        let turn =
            ClassifyPrompt::default().user_turn(&log.snapshot(), &with_id("0", "programmer"));
        assert!(turn.contains("[agent call] start_session {\"agent\":\"artist\"}"));
        assert!(turn.contains("[pending call] start_session {\"agent\":\"programmer\"}"));
        assert_eq!(turn.matches("programmer\"").count(), 1, "{turn}");
        // A call logged after it has not come before it.
        assert!(turn.contains(
            "[agent call made alongside the pending one] start_session {\"agent\":\"tester\"}"
        ));
    }

    #[test]
    fn only_the_latest_calls_are_shown_and_long_text_is_cut() {
        let log = IntentLog::new();
        log.push(IntentEntry::User("x".repeat(MAX_USER_CHARS + 10)));
        for n in 0..MAX_CALLS + 5 {
            let read = ToolCall {
                id: format!("r{n}"),
                ..call("read", json!({"path": format!("f{n}")}))
            };
            log.push_calls([read].iter());
        }
        let turn = ClassifyPrompt::default().user_turn(&log.snapshot(), &call("shell", json!({})));
        assert!(turn.contains("… [cut]"));
        assert!(!turn.contains("\"f4\""));
        assert!(turn.contains("\"f5\""));
        assert!(turn.contains(&format!("\"f{}\"", MAX_CALLS + 4)));
    }

    /// A request as the canned provider saw it: model id, user turn,
    /// reasoning level and output bound.
    type Seen = (String, String, ThinkingLevel, Option<u64>);

    /// Answers every request with `reply` and records what it was sent.
    struct Canned {
        reply: AssistantMessage,
        /// Answers the first request in place of `reply`.
        first: Mutex<Option<AssistantMessage>>,
        seen: Mutex<Vec<Seen>>,
    }

    impl Canned {
        fn new(text: &str) -> Arc<Self> {
            Arc::new(Self {
                reply: AssistantMessage {
                    content: vec![AssistantContent::Text { text: text.into() }],
                    stop_reason: StopReason::Stop,
                    usage: Usage {
                        input: 300,
                        output: 4,
                        ..Usage::default()
                    },
                    provider: "canned".into(),
                    model: "m".into(),
                    error_message: None,
                    failure: None,
                    timestamp: 0,
                },
                first: Mutex::new(None),
                seen: Mutex::new(Vec::new()),
            })
        }
    }

    impl Provider for Canned {
        fn name(&self) -> &str {
            "canned"
        }

        fn stream(
            &self,
            request: &Request<'_>,
            _on_event: &mut dyn FnMut(crate::provider::StreamEvent),
            _cancel: &CancelToken,
        ) -> AssistantMessage {
            let Message::User(user) = &request.messages[0] else {
                panic!("one user turn");
            };
            self.seen.lock().unwrap().push((
                request.model.id.clone(),
                user.plain_text(),
                request.thinking,
                request.model.max_tokens,
            ));
            let first = self.first.lock().unwrap().take();
            first.unwrap_or_else(|| self.reply.clone())
        }
    }

    fn spec(id: &str) -> ModelSpec {
        ModelSpec {
            reasoning_budget: None,
            provider: "canned".into(),
            id: id.into(),
            context_window: 8192,
            max_tokens: None,
            thinking: ThinkingLevel::High,
        }
    }

    fn session_ctx(provider: Arc<Canned>, intent: IntentLog) -> ToolContext {
        let mut ctx = ToolContext::new("/proj");
        ctx.session = Some(SessionView {
            id: None,
            intent,
            provider,
            model: spec("session-model"),
        });
        ctx
    }

    #[test]
    fn a_choice_is_its_own_model_or_the_sessions_under_another_id() {
        let session_provider = Canned::new("ALLOW");
        let ctx = session_ctx(session_provider, IntentLog::new());
        let session = ctx.session.as_ref();
        assert!(ModelChoice::default().resolve(None).is_none());
        let (_, model) = ModelChoice::default().resolve(session).unwrap();
        assert_eq!(model.id, "session-model");
        let cheaper = ModelChoice {
            own: None,
            session_model: Some("haiku".into()),
        };
        let (_, model) = cheaper.resolve(session).unwrap();
        assert_eq!(model.id, "haiku");
        let own = ModelChoice::own(Canned::new("ALLOW"), spec("reviewer"));
        assert_eq!(own.resolve(None).unwrap().1.id, "reviewer");
    }

    #[test]
    fn the_model_reviewer_asks_the_session_model_unless_given_its_own() {
        let pending = call("shell", json!({"command": "cargo build"}));
        let mut reviewer = ModelClassifier::new(ClassifyPrompt::default(), CancelToken::new());
        // Nothing to judge against: a call from outside a session, or before
        // the user said anything.
        assert!(matches!(
            reviewer.classify(&pending, &ToolContext::new("/proj")),
            Verdict::Unavailable { .. }
        ));
        let session = Canned::new("ALLOW\nbuilding is the task");
        assert!(matches!(
            reviewer.classify(&pending, &session_ctx(session.clone(), IntentLog::new())),
            Verdict::Unavailable { .. }
        ));

        let intent = IntentLog::new();
        intent.push(IntentEntry::User("build it".into()));
        let ctx = session_ctx(session.clone(), intent);
        assert_eq!(
            reviewer.classify(&pending, &ctx),
            Verdict::Allow {
                reason: "building is the task".into()
            }
        );
        let seen = session.seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 1);
        let (model, turn, thinking, max_tokens) = &seen[0];
        assert_eq!(model, "session-model");
        assert!(turn.contains("[user]\nbuild it"));
        assert_eq!(*thinking, ThinkingLevel::Off);
        assert_eq!(*max_tokens, Some(VERDICT_TOKENS));

        let own = Canned::new("BLOCK\nnot asked for");
        let meter = SpentMeter::default();
        let mut reviewer = ModelClassifier::new(ClassifyPrompt::default(), CancelToken::new())
            .with_model(own.clone(), spec("reviewer-model"))
            .with_spent(meter.clone());
        assert!(matches!(
            reviewer.classify(&pending, &ctx),
            Verdict::Block { .. }
        ));
        // What the review spent is the host's to take, once.
        assert_eq!((meter.take().input, meter.take().input), (300, 0));
        assert_eq!(own.seen.lock().unwrap()[0].0, "reviewer-model");
        assert_eq!(session.seen.lock().unwrap().len(), 1);
    }

    /// A model that reasons whatever it is asked spends the room for the
    /// verdict on it; asked once more with room for both, it answers.
    #[test]
    fn a_reply_without_a_verdict_is_asked_for_once_more_with_more_room() {
        let pending = call("shell", json!({"command": "cargo build"}));
        let intent = IntentLog::new();
        intent.push(IntentEntry::User("build it".into()));
        let provider = Canned::new("Builds the project.\nALLOW");
        let mut cut = provider.reply.clone();
        cut.content.clear();
        cut.stop_reason = StopReason::Length;
        *provider.first.lock().unwrap() = Some(cut);
        let meter = SpentMeter::default();
        let mut reviewer = ModelClassifier::new(ClassifyPrompt::default(), CancelToken::new())
            .with_spent(meter.clone());
        let ctx = session_ctx(provider.clone(), intent.clone());
        assert!(matches!(
            reviewer.classify(&pending, &ctx),
            Verdict::Allow { .. }
        ));
        let rooms = |provider: &Canned| -> Vec<Option<u64>> {
            provider.seen.lock().unwrap().iter().map(|s| s.3).collect()
        };
        assert_eq!(
            rooms(&provider),
            [Some(VERDICT_TOKENS), Some(VERDICT_RETRY_TOKENS)]
        );
        // Both calls were spent.
        assert_eq!(meter.take().input, 600);

        // Twice without a verdict: the user is asked, and the log says why.
        let silent = Canned::new("");
        let verdict = reviewer.classify(&pending, &session_ctx(silent.clone(), intent.clone()));
        let Verdict::Unavailable { reason } = verdict else {
            panic!("{verdict:?}");
        };
        assert!(reason.contains("of 4096 tokens"), "{reason}");
        assert_eq!(rooms(&silent).len(), 2);

        // A failed call is not asked again: the provider did that.
        let failing = Canned::new("");
        let mut failed = failing.reply.clone();
        failed.stop_reason = StopReason::Error;
        *failing.first.lock().unwrap() = Some(failed);
        assert!(matches!(
            reviewer.classify(&pending, &session_ctx(failing.clone(), intent)),
            Verdict::Unavailable { .. }
        ));
        assert_eq!(rooms(&failing).len(), 1);
    }
}
