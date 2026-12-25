//! Permission rules and the hook that enforces them.
//!
//! Rules live per tool as `pattern = decision` tables; among the rules that
//! match a call the strictest wins (`deny` over `ask` over `allow`). The mode
//! decides which rules count and what happens to calls none covers: only
//! `configured` takes the configured `allow` rules in full (`auto` takes the
//! narrow ones), every mode keeps their `deny` and `ask`, and answers given
//! "for this session" count everywhere but in `all`. In `auto` a reviewer
//! model decides what would otherwise be a prompt. Reading inside the project, loading a skill and a short list
//! of read-only shell commands never prompt, so long as those commands read
//! inside the project too.
//!
//! Shell commands are split on `&&`, `||`, `;`, `|`, a background `&` and
//! newlines; every part
//! must be allowed for the whole to pass, while a `deny` or `ask` on any part
//! applies to the whole. Command substitution (`$(...)`, backticks) is never
//! auto-allowed by an `allow` rule.
//!
//! A command is read in the language of the shell that runs it
//! ([`ShellSyntax`]): a fish command as the POSIX one it means, and one the
//! checks cannot read that way as a substitution, which nothing allows
//! without asking.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

use crate::agent::{Hooks, ToolDecision};
use crate::cancel::CancelToken;
use crate::classifier::{Classifier, Verdict};
use crate::message::ToolCall;
use crate::refusals::Refusals;
use crate::tool::{CommandDir, ShellSyntax, ToolContext, SHELL_TOOL};

mod shell;

use shell::{
    critical_removal, delegating_command, destructive_command, home, names_a_place_outside,
    parse_in, reaches_beyond, reads_outside, runs_through_options, skip_git_globals, split_shell,
};
pub use shell::{
    is_read_only_command, shell_parts, shell_parts_from, shell_parts_in, ShellPart, ShellWord,
};

/// Which rules count and what happens to calls none covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// Ask about everything but project reads and read-only commands; the
    /// configured `allow` rules do not count.
    Ask,
    /// Read only, the web included: the agent explores and answers with a
    /// plan; every tool that could change something is refused.
    Plan,
    /// Also edit and write inside the project, and use the web, without a
    /// prompt; commands still ask. The configured `allow` rules do not count.
    #[serde(alias = "accept-edits")]
    Edit,
    /// The configured rules decide, and "allow always" adds to them; what
    /// none covers asks.
    Configured,
    /// The configured rules decide, less the broad `allow` ones that would
    /// let any program run; edits inside the project pass, and what none
    /// covers goes to a reviewer model instead of a prompt. The default.
    #[default]
    Auto,
    /// Allow everything the rules do not refuse or send to a prompt.
    All,
}

impl Mode {
    /// Every mode, in the order the UI lists and cycles through them.
    pub const ALL: [Mode; 6] = [
        Mode::Ask,
        Mode::Plan,
        Mode::Edit,
        Mode::Configured,
        Mode::Auto,
        Mode::All,
    ];

    /// The kebab-case spelling used in configuration and the status bar.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Mode::Ask => "ask",
            Mode::Plan => "plan",
            Mode::Edit => "edit",
            Mode::Configured => "configured",
            Mode::Auto => "auto",
            Mode::All => "all",
        }
    }

    /// The mode after this one, wrapping from `all` back to `ask`.
    #[must_use]
    pub fn next(self) -> Mode {
        let index = Mode::ALL.iter().position(|m| *m == self).unwrap_or(0);
        Mode::ALL[(index + 1) % Mode::ALL.len()]
    }
}

/// How a tool call came to run or not, kept with its result for the record:
/// the session log holds it and the transcript shows it, the model never
/// sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionNote {
    pub by: DecidedBy,
    pub allowed: bool,
    /// For an answer of the user's, how long it holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lasting: Option<Lasting>,
    /// The reviewer's reason, or the words the user denied with.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

impl PermissionNote {
    #[must_use]
    pub fn new(by: DecidedBy, allowed: bool) -> Self {
        Self {
            by,
            allowed,
            lasting: None,
            reason: String::new(),
        }
    }
}

/// Who decided a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecidedBy {
    /// The rules, the mode or a safe default, without asking anyone.
    Rules,
    /// Plan mode, which refuses what could change something.
    Plan,
    /// A command hook, which approved or blocked the call.
    Hook,
    /// The `auto` mode reviewer.
    Reviewer,
    /// The user, answering a permission card.
    User,
    /// No one: the run had no one to ask (a subagent, a headless run), so
    /// what would have asked was refused.
    Unattended,
}

/// How long a user's answer holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lasting {
    Once,
    Session,
    /// A rule written to the project's configuration.
    Project,
    /// A rule written to the global configuration.
    Global,
}

/// Whether a call can change nothing: a read, a skill, a web read, a
/// question, `recall`, `sessions`, `checklist`, a look at what the agent set
/// going, at its debug session or at its terminals, or a shell command made
/// only of read-only parts without substitution, read as `shell` reads it.
#[must_use]
pub fn is_read_only_call(call: &ToolCall, shell: ShellSyntax) -> bool {
    not_read_only(call, shell).is_none()
}

/// The tool that starts agent sessions.
const START_SESSION_TOOL: &str = "start_session";

/// Whether `call` starts a session that runs as a delegate — a fresh one, or
/// a fork run out of sight — held to the panel's mode while it runs, rather
/// than a fork opened in a panel, which is the user's session from its start.
#[must_use]
pub fn starts_delegate(call: &ToolCall) -> bool {
    call.name == START_SESSION_TOOL
        && !(text_arg(call, "context") == "fork" && text_arg(call, "show") == "panel")
}

/// Why a call could change something, or `None` when it cannot: for a shell
/// command, what in it is not look-only, so a refusal can name it; empty for
/// any other tool.
fn not_read_only(call: &ToolCall, shell: ShellSyntax) -> Option<String> {
    match call.name.as_str() {
        // The web tools read the web; nothing on this machine changes. A
        // question to the user changes nothing either, nor does `recall`,
        // which only reads the project's history and code, or `sessions`,
        // which lists the agent sessions, nor `checklist`, the agent's own notes.
        "read" | "skill" | "fetch" | "web_search" | "question" | "recall" | "sessions"
        | "checklist" => None,
        // Listing what the agent set going changes nothing; stopping it does.
        "jobs" if call.arguments.get("stop").is_none() => None,
        // Reading the debug session changes nothing; every other action runs
        // or stops the program.
        "debug" if call.arguments["action"] == "state" => None,
        // Looking at the agent's own terminals changes nothing; typing into
        // one, interrupting or closing it does.
        "terminals" if terminals_looks(call) => None,
        SHELL_TOOL => {
            command_not_read_only(call.arguments["command"].as_str().unwrap_or(""), shell)
        }
        _ => Some(String::new()),
    }
}

/// What in shell `command` is not look-only, as [`not_read_only`] tells it.
fn command_not_read_only(command: &str, shell: ShellSyntax) -> Option<String> {
    let Some((_, parsed)) = parse_in(command, shell) else {
        return Some("a command that cannot be read as a whole".to_string());
    };
    if parsed.has_substitution {
        return Some("a command substitution".to_string());
    }
    if parsed.parts.is_empty() {
        return Some("an empty command".to_string());
    }
    parsed
        .parts
        .iter()
        .find(|part| !is_read_only_command(part))
        .map(|part| format!("`{part}`"))
}

/// Whether a `terminals` call only looks: lists the agent's terminals,
/// reads one's output or its screen.
fn terminals_looks(call: &ToolCall) -> bool {
    matches!(
        call.arguments["action"].as_str(),
        None | Some("list" | "read" | "screen")
    )
}

/// Whether a call runs a shell command line: a `shell` call, or a line
/// typed into one of the agent's terminals at its prompt. Both are judged
/// part by part under the `shell` rules.
/// Where a command line of the call starts: the project's directory, the
/// one a terminal session's shell has moved to, or `None` when that cannot
/// be told.
fn command_start(ctx: &ToolContext) -> Option<&Path> {
    match &ctx.runs_in {
        CommandDir::Cwd => Some(&ctx.cwd),
        CommandDir::At(dir) => Some(dir),
        CommandDir::Unknown => None,
    }
}

fn runs_command_line(call: &ToolCall, ctx: &ToolContext) -> bool {
    call.name == SHELL_TOOL || ctx.tool.typed_at_prompt
}

/// The calls no mode asks about, though a rule may still refuse one. Each
/// changes nothing; or it is put to the user already — a question, or a
/// card whose command, goal or loop runs only when the user picks it; or
/// it touches only what the agent itself set going: listing or stopping
/// its jobs, looking at, interrupting or closing its terminals. The plan
/// guard lets them through and the mode allows them, from this one list.
fn asks_no_one(call: &ToolCall) -> bool {
    match call.name.as_str() {
        // `recall` reads the project's own session logs (under the
        // configuration directory), its git history and its code;
        // `sessions` lists the agent sessions; a skill's text may live outside the
        // project.
        "skill" | "question" | "recall" | "sessions" | "jobs" | "checklist" | "suggest_command"
        | "suggest_goal" | "suggest_loop" => true,
        // Typing into a terminal is judged by what it types.
        "terminals" => call.arguments["action"].as_str() != Some("send"),
        "debug" => call.arguments["action"] == "state",
        _ => false,
    }
}

/// Whether a `debug` call only moves on or looks at a program already
/// launched: anything but `start` and `evaluate`.
fn debug_moves_only(call: &ToolCall) -> bool {
    matches!(
        call.arguments["action"].as_str(),
        Some(
            "state"
                | "breakpoint"
                | "continue"
                | "step_over"
                | "step_in"
                | "step_out"
                | "pause"
                | "stop"
                | "frame"
        )
    )
}

/// Refuses every call that could change something while the shared mode is
/// [`Mode::Plan`]. It sits first in the hook chain, ahead of command hooks,
/// so nothing — not even a hook's approval — lets a change through in plan
/// mode; in every other mode it does nothing. A session started as a
/// delegate goes through — a fresh one, or a fork run out of sight: it runs
/// in plan mode under a guard of its own; a fork opened in a panel is the
/// user's session from its start, in its own mode, and is refused. So
/// does an MCP tool: only its server and the user know what it changes, so
/// the permission rules decide it, and ask when they do not. And so does
/// `suggest_command`, which runs nothing itself: the panel shows its card
/// without `[Run]` in plan mode, so the user can still copy the command.
/// `suggest_goal` and `suggest_loop` start nothing themselves either: what
/// the user starts on their card runs in plan mode like a typed request.
/// Stopping what the agent itself set going — `jobs` stopping one, or
/// interrupting or closing one of its terminals — changes nothing the user
/// owns, so it passes too. `send_message` stays refused: the agent it reaches
/// is not in plan mode, and could make the change this one may not.
pub struct PlanGuard {
    mode: ModeHandle,
    /// What the model reads for a refusal.
    reason: String,
    /// Whether it refused the call judged last.
    refused: bool,
}

impl PlanGuard {
    #[must_use]
    pub fn new(mode: ModeHandle) -> Self {
        Self {
            mode,
            reason: Refusals::default().plan_mode,
            refused: false,
        }
    }

    /// Refuse with the texts of `system/permissions.md`.
    #[must_use]
    pub fn with_refusals(mut self, refusals: &Refusals) -> Self {
        self.reason = refusals.plan_mode.clone();
        self
    }
}

impl Hooks for PlanGuard {
    fn before_tool_call(&mut self, call: &ToolCall, ctx: &ToolContext) -> ToolDecision {
        if self.mode.get() != Mode::Plan
            || starts_delegate(call)
            || asks_no_one(call)
            || ctx.tool.mcp
        {
            return ToolDecision::Allow;
        }
        let not_look_only = if ctx.tool.typed_at_prompt {
            command_not_read_only(&subject_of(call, ctx), ctx.tool.shell)
        } else {
            not_read_only(call, ctx.tool.shell)
        };
        let Some(what) = not_look_only else {
            return ToolDecision::Allow;
        };
        self.refused = true;
        // Naming the part that is not look-only lets the model take another
        // way at once instead of guessing.
        let reason = if what.is_empty() {
            self.reason.clone()
        } else {
            format!("{} (not look-only: {what})", self.reason)
        };
        ToolDecision::Block { reason }
    }

    fn take_permission(&mut self) -> Option<PermissionNote> {
        // Only a refusal is the guard's to record; a call it lets through is
        // the rest of the chain's to decide.
        std::mem::take(&mut self.refused).then(|| PermissionNote::new(DecidedBy::Plan, false))
    }
}

/// The permission mode shared between the UI and the agent thread.
///
/// Like [`crate::CancelToken`], a cloneable atomic: the panel flips it and
/// the hooks read it on the next tool call, so a switch made during a run
/// applies to that run without a channel round-trip.
#[derive(Debug, Clone)]
pub struct ModeHandle {
    mode: Arc<AtomicU8>,
    /// The handle of the run that delegated this one, whose plan mode
    /// overrides this one's own while it lasts.
    parent: Option<Arc<ModeHandle>>,
}

impl ModeHandle {
    #[must_use]
    pub fn new(mode: Mode) -> Self {
        let handle = Self {
            mode: Arc::new(AtomicU8::new(0)),
            parent: None,
        };
        handle.set(mode);
        handle
    }

    /// The mode of a run delegated from the one `parent` steers: `own`, the
    /// mode its definition names, else the parent's as it switches. Plan
    /// mode lets a delegation through only because the delegate cannot
    /// change anything either, so the parent's plan mode, switched on at
    /// any time, overrides `own`.
    #[must_use]
    pub fn following(parent: &ModeHandle, own: Option<Mode>) -> Self {
        match own {
            None => parent.clone(),
            Some(own) => {
                let mut handle = Self::new(own);
                handle.parent = Some(Arc::new(parent.clone()));
                handle
            }
        }
    }

    #[must_use]
    pub fn get(&self) -> Mode {
        if self
            .parent
            .as_ref()
            .is_some_and(|parent| parent.get() == Mode::Plan)
        {
            return Mode::Plan;
        }
        let index = self.mode.load(Ordering::Acquire) as usize;
        Mode::ALL.get(index).copied().unwrap_or_default()
    }

    pub fn set(&self, mode: Mode) {
        let index = Mode::ALL.iter().position(|m| *m == mode).unwrap_or(0);
        self.mode.store(index as u8, Ordering::Release);
    }
}

/// Ordered from most to least permissive so `max` yields the strictest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Allow,
    Ask,
    Deny,
}

/// One `pattern = decision` table per tool.
pub type RuleTables = BTreeMap<String, BTreeMap<String, Decision>>;

/// `[ai.permissions]`: a mode plus one `pattern = decision` table per tool.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionRules {
    #[serde(default)]
    pub mode: Mode,
    #[serde(flatten, default)]
    pub tools: RuleTables,
    /// Answers given "for this session", kept apart from the configured
    /// rules because they count in modes those do not; never written out.
    #[serde(skip)]
    pub session: RuleTables,
    /// "Allow always" answers given for the project, kept in termide's own
    /// data rather than in the repository (whose config may not allow
    /// anything); they count as the configured rules do. Never written out
    /// with the config.
    #[serde(skip)]
    pub granted: RuleTables,
}

impl PermissionRules {
    pub fn add(&mut self, tool: &str, pattern: &str, decision: Decision) {
        add_rule(&mut self.tools, tool, pattern, decision);
    }

    /// Record an answer given for this session.
    pub fn add_session(&mut self, tool: &str, pattern: &str, decision: Decision) {
        add_rule(&mut self.session, tool, pattern, decision);
    }

    /// Strictest decision among the configured rules of `tool` that match
    /// `subject`.
    #[must_use]
    pub fn evaluate(&self, tool: &str, subject: &str) -> Option<Decision> {
        let configured = evaluate_rules(&self.tools, tool, subject);
        let granted = evaluate_rules(&self.granted, tool, subject);
        configured.max(granted)
    }

    /// Strictest decision among this session's answers for `tool` that match
    /// `subject`.
    #[must_use]
    pub fn evaluate_session(&self, tool: &str, subject: &str) -> Option<Decision> {
        evaluate_rules(&self.session, tool, subject)
    }

    /// [`PermissionRules::evaluate`] without the broad `allow` rules `auto`
    /// mode sets aside.
    #[must_use]
    pub fn evaluate_narrow(&self, tool: &str, subject: &str) -> Option<Decision> {
        [&self.tools, &self.granted]
            .into_iter()
            .flat_map(|tables| tool_tables(tables, tool))
            .flatten()
            .filter(|(pattern, decision)| {
                **decision != Decision::Allow || !broad_allow(tool, pattern)
            })
            .filter(|(pattern, _)| rule_matches(tool, pattern, subject))
            .map(|(_, decision)| *decision)
            .max()
    }
}

/// Whether an `allow` pattern would let any program run, which `auto` mode
/// leaves to the reviewer instead: a whole tool, a delegation to another
/// agent, or a wildcard after an interpreter, a script runner or a wrapper
/// (`python*`, `npm run *`, `env *`). A pattern without a wildcard names
/// one command and stays.
#[must_use]
fn broad_allow(tool: &str, pattern: &str) -> bool {
    if tool == START_SESSION_TOOL {
        return true;
    }
    if !pattern.contains('*') {
        return false;
    }
    let fixed = pattern.trim().trim_end_matches('*').trim();
    if fixed.is_empty() {
        return true;
    }
    // What the pattern fixes, followed by an argument its wildcard would take.
    tool == SHELL_TOOL && delegating_command(&format!("{fixed} x"))
}

fn add_rule(tables: &mut RuleTables, tool: &str, pattern: &str, decision: Decision) {
    tables
        .entry(rule_tool(tool).to_string())
        .or_default()
        .insert(pattern.to_string(), decision);
}

/// The table a rule about `tool` is recorded in: a `write` creates or
/// replaces what an `edit` changes, so both are `edit` rules.
fn rule_tool(tool: &str) -> &str {
    if tool == "write" {
        "edit"
    } else {
        tool
    }
}

/// The rule tables that count for `tool`: its own, and for `edit` and
/// `write` both, a configuration may still keep `write` rules of its own.
fn tool_tables<'a>(
    tables: &'a RuleTables,
    tool: &'a str,
) -> impl Iterator<Item = &'a BTreeMap<String, Decision>> {
    let edits = matches!(tool, "edit" | "write");
    tables
        .iter()
        .filter(move |(name, _)| {
            if edits {
                matches!(name.as_str(), "edit" | "write")
            } else {
                name.as_str() == tool
            }
        })
        .map(|(_, table)| table)
}

/// Whether the rule `pattern` of `tool` matches `subject`. For a file tool
/// a pattern starting with `./` is held to the project: `./**` is every
/// file in it and none outside, whose paths are absolute.
fn rule_matches(tool: &str, pattern: &str, subject: &str) -> bool {
    if matches!(tool, "read" | "edit" | "write") {
        if let Some(rest) = pattern.strip_prefix("./") {
            return !Path::new(subject).is_absolute()
                && !subject.starts_with("..")
                && wildcard_match(rest, subject);
        }
    }
    wildcard_match(pattern, subject)
}

fn evaluate_rules(tables: &RuleTables, tool: &str, subject: &str) -> Option<Decision> {
    tool_tables(tables, tool)
        .flatten()
        .filter(|(pattern, _)| rule_matches(tool, pattern, subject))
        .map(|(_, decision)| *decision)
        .max()
}

/// Glob-style match: `*` spans any text (slashes included), `?` one
/// character, a leading `**/` is optional so `**/.env` also matches `.env`.
#[must_use]
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    if let Some(rest) = pattern.strip_prefix("**/") {
        if wildcard_match(rest, text) {
            return true;
        }
    }
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            while p < pattern.len() && pattern[p] == '*' {
                p += 1;
            }
            star = Some((p, t));
        } else if let Some((sp, st)) = star {
            p = sp;
            t = st + 1;
            star = Some((sp, t));
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

/// What the user is asked about.
#[derive(Debug, Clone, PartialEq)]
pub struct PermissionRequest {
    pub tool: String,
    /// The command line or the project-relative path being acted on.
    pub subject: String,
    pub call: ToolCall,
    /// Rule pattern offered for the answers that last beyond this call.
    pub suggested_pattern: String,
    /// Whether "allow always" is on offer: in `configured` and `auto`, the
    /// modes the configured rules count in, with somewhere to write the rule,
    /// and only where every part's pattern states its scope — a command that
    /// destroys or runs some other program, alone or in a bundle, leaves no
    /// rule behind.
    pub can_persist: bool,
    /// Whether "allow for the session" is on offer: not for a command that
    /// destroys, which is allowed once at a time. Denying for the session is
    /// always on offer, since it tightens rather than trusts.
    pub can_allow_session: bool,
    /// For a shell command, the parts the question is about — those no rule
    /// or safe default settles — each with the rule an answer can record for
    /// it; empty for other tools, whose `suggested_pattern` is the rule.
    pub parts: Vec<AskedPart>,
    /// The rules an answer outlasting the call may record instead, narrowest
    /// first, `suggested_pattern` among them: a file, its folders, the whole
    /// project; a command whole, with its subcommand, with its program. The
    /// user picks one; fewer than two leaves nothing to pick.
    pub scopes: Vec<String>,
    /// The scope offered first, an index into `scopes`.
    pub preferred_scope: usize,
}

/// A part of a command line the user is asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskedPart {
    pub text: String,
    /// The rule an answer beyond this call records; `None` when none can
    /// stand for it (its program's directory is unknown, or it runs a
    /// command substitution), so it is answered for this call only.
    pub pattern: Option<String>,
    /// The rules the user may pick instead of `pattern`, narrowest first;
    /// empty when only `pattern` can stand for it (a read beyond the
    /// project names that one command).
    pub scopes: Vec<String>,
}

impl PermissionRequest {
    /// The rules an answer beyond this call records, one per part for a
    /// shell command.
    #[must_use]
    pub fn patterns(&self) -> Vec<String> {
        if self.tool == SHELL_TOOL {
            self.parts
                .iter()
                .filter_map(|p| p.pattern.clone())
                .collect()
        } else {
            vec![self.suggested_pattern.clone()]
        }
    }

    /// The rules an answer recording `scope` stands for: that scope when it
    /// is one the request offers, [`Self::patterns`] otherwise, so an answer
    /// cannot carry a rule the card did not show.
    #[must_use]
    pub fn patterns_for(&self, scope: Option<&str>) -> Vec<String> {
        match scope {
            Some(scope) if self.scopes.iter().any(|s| s == scope) => vec![scope.to_string()],
            _ => self.patterns(),
        }
    }

    /// Whether an answer can outlast this call: some rule can be recorded.
    #[must_use]
    pub fn can_remember(&self) -> bool {
        !self.patterns().is_empty()
    }
}

/// The answers of a permission prompt: once, for the session or always
/// (in the project's configuration or the global one), a denial for now or
/// for the session, and a denial that tells the model what to do instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermissionAnswer {
    AllowOnce,
    AllowSession,
    /// Allowed, and the rule written to the project's configuration.
    AllowAlways,
    /// Allowed, and the rule written to the global configuration.
    AllowAlwaysGlobal,
    Deny,
    DenySession,
    /// Denied, with the user's words returned to the model as the reason.
    DenyWithReason(String),
}

/// An answer, and for one outlasting the call the scope the user picked
/// among the request's `scopes`; `None` keeps the rules it suggested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionReply {
    pub answer: PermissionAnswer,
    pub scope: Option<String>,
}

impl From<PermissionAnswer> for PermissionReply {
    fn from(answer: PermissionAnswer) -> Self {
        Self {
            answer,
            scope: None,
        }
    }
}

/// Where an "allow always" rule is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersistScope {
    /// The project's `.termide/config.toml`.
    Project,
    /// The global configuration.
    Global,
}

/// Blocks on the agent thread until the user answers.
pub trait PermissionPrompter: Send {
    fn ask(&mut self, request: &PermissionRequest) -> PermissionAnswer;

    /// [`Self::ask`] for a call that can be given up while the question is
    /// open: once `withdrawn` is cancelled the question is taken back and
    /// the call denied. A prompter that answers at once has nothing to take
    /// back.
    fn ask_for_call(
        &mut self,
        request: &PermissionRequest,
        withdrawn: Option<&CancelToken>,
    ) -> PermissionAnswer {
        let _ = withdrawn;
        self.ask(request)
    }

    /// [`Self::ask_for_call`] with the scope the user picked for an answer
    /// outlasting the call; a prompter that offers no pick keeps the rules
    /// the request suggested.
    fn ask_scoped(
        &mut self,
        request: &PermissionRequest,
        withdrawn: Option<&CancelToken>,
    ) -> PermissionReply {
        self.ask_for_call(request, withdrawn).into()
    }

    /// Whether a person answers; a prompter that answers alone is recorded
    /// as such, not as the user.
    fn attended(&self) -> bool {
        true
    }
}

/// A prompter that answers every question with the same denial, for a run
/// with no one to ask — a headless run, or a subagent whose parent has no
/// panel to put a card in: anything the rules and mode do not already allow
/// is refused with a reason the model reads, rather than waiting on no one.
pub struct AutoDenyPrompter {
    reason: String,
}

impl AutoDenyPrompter {
    #[must_use]
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

impl PermissionPrompter for AutoDenyPrompter {
    fn ask(&mut self, _request: &PermissionRequest) -> PermissionAnswer {
        PermissionAnswer::DenyWithReason(self.reason.clone())
    }

    fn attended(&self) -> bool {
        false
    }
}

// Permission prompts across a thread boundary: the agent thread blocks
// inside `before_tool_call` until the user answers, so the request travels
// over a channel and the wait wakes regularly to notice an abort.

/// One outstanding prompt: the request and the channel for its answer.
pub struct PermissionEnvelope {
    pub id: u64,
    pub request: PermissionRequest,
    pub reply: Sender<PermissionReply>,
    /// Cancelled once no one waits for the answer any more — the call was
    /// given up — so the panel takes the card down.
    pub withdrawn: CancelToken,
    /// The delegate that asks, when it is not the panel's own agent: its
    /// card is headed with its name, and what it grants stays with its task.
    pub delegate: Option<String>,
    /// The id of the `start_session` call that handed the delegate its task, so a
    /// panel following that task can take the card.
    pub task: Option<String>,
}

/// Cloneable, so the hooks of calls that come in another way — tools served
/// to an external agent — ask on the same channel the panel answers.
#[derive(Clone)]
pub struct ChannelPrompter {
    tx: Sender<PermissionEnvelope>,
    cancel: CancelToken,
    next_id: u64,
    /// Who asks, when it is not the panel's own agent.
    delegate: Option<String>,
    /// The `start_session` call that handed it its task.
    task: Option<String>,
    /// Ends the wait besides `cancel`: a delegate's own stop, which the
    /// panel's run does not see.
    stop: Option<CancelToken>,
}

impl std::fmt::Debug for ChannelPrompter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChannelPrompter").finish_non_exhaustive()
    }
}

impl ChannelPrompter {
    /// This prompter for the delegate `agent`, whose run ends with `stop`:
    /// its requests reach the same user, on cards headed with its name.
    #[must_use]
    pub fn for_delegate(&self, agent: &str, stop: CancelToken) -> Self {
        Self {
            delegate: Some(agent.to_string()),
            stop: Some(stop),
            ..self.clone()
        }
    }

    /// This prompter for the task the `start_session` call `call` handed over: its
    /// cards say so, for a panel following the task to take them.
    #[must_use]
    pub fn for_task(&self, call: &str) -> Self {
        Self {
            task: Some(call.to_string()),
            ..self.clone()
        }
    }

    /// This prompter, no longer ending with the panel's run: for a delegate
    /// handed over in the background, which only its own stop ends.
    #[must_use]
    pub fn detached(&self) -> Self {
        Self {
            cancel: CancelToken::new(),
            ..self.clone()
        }
    }

    fn stopped(&self) -> bool {
        self.cancel.is_cancelled() || self.stop.as_ref().is_some_and(CancelToken::is_cancelled)
    }
}

/// Build a prompter and the receiver the panel polls from `tick()`.
pub fn permission_channel(cancel: CancelToken) -> (ChannelPrompter, Receiver<PermissionEnvelope>) {
    let (tx, rx) = mpsc::channel();
    (
        ChannelPrompter {
            tx,
            cancel,
            next_id: 0,
            delegate: None,
            task: None,
            stop: None,
        },
        rx,
    )
}

impl PermissionPrompter for ChannelPrompter {
    fn ask(&mut self, request: &PermissionRequest) -> PermissionAnswer {
        self.ask_for_call(request, None)
    }

    fn ask_for_call(
        &mut self,
        request: &PermissionRequest,
        withdrawn: Option<&CancelToken>,
    ) -> PermissionAnswer {
        self.ask_scoped(request, withdrawn).answer
    }

    fn ask_scoped(
        &mut self,
        request: &PermissionRequest,
        withdrawn: Option<&CancelToken>,
    ) -> PermissionReply {
        let (reply, answer) = mpsc::channel();
        self.next_id += 1;
        // Cancelled here too when the run stops, so the card goes either way.
        let withdrawn = withdrawn.cloned().unwrap_or_default();
        let envelope = PermissionEnvelope {
            id: self.next_id,
            request: request.clone(),
            reply,
            withdrawn: withdrawn.clone(),
            delegate: self.delegate.clone(),
            task: self.task.clone(),
        };
        if self.tx.send(envelope).is_err() {
            // The panel is gone; nobody can approve anything.
            return PermissionAnswer::Deny.into();
        }
        loop {
            match answer.recv_timeout(Duration::from_millis(100)) {
                Ok(reply) => return reply,
                Err(RecvTimeoutError::Timeout) if self.stopped() || withdrawn.is_cancelled() => {
                    withdrawn.cancel();
                    return PermissionAnswer::Deny.into();
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return PermissionAnswer::Deny.into(),
            }
        }
    }
}

/// Called when the user chose "allow always", so the host can persist the
/// rule to the configuration `scope` names.
pub type PersistRule = Box<dyn FnMut(&str, &str, Decision, PersistScope) + Send>;

/// [`Hooks`] implementation that evaluates rules and prompts through a
/// [`PermissionPrompter`].
pub struct PermissionHooks {
    /// The configured rules and this session's answers.
    rules: PermissionRules,
    /// The live mode; `rules.mode` is only its initial value.
    mode: ModeHandle,
    prompter: Box<dyn PermissionPrompter>,
    persist: Option<PersistRule>,
    /// Who decides in place of the prompt in `auto` mode; without one, `auto`
    /// asks what it would review.
    classifier: Option<Box<dyn Classifier>>,
    breaker: Breaker,
    /// Who decided the call judged last, until the loop takes it.
    note: Option<PermissionNote>,
    /// What the model reads when a call is refused.
    refusals: Refusals,
}

/// How many blocks in a row, and in all, pause the reviewer and put the
/// questions back to the user: a run blocked over and over has likely lost
/// its way, or the reviewer lacks context the user has.
const BLOCKS_IN_A_ROW: u32 = 3;
const BLOCKS_IN_ALL: u32 = 20;

/// The reviewer's block count, and whether it is paused.
#[derive(Debug, Default, Clone, Copy)]
struct Breaker {
    consecutive: u32,
    total: u32,
    paused: bool,
}

impl Breaker {
    fn block(&mut self) {
        self.consecutive += 1;
        self.total += 1;
        if self.consecutive >= BLOCKS_IN_A_ROW || self.total >= BLOCKS_IN_ALL {
            self.paused = true;
        }
    }
}

/// A shell command's verdict: the decision, the parts a question would be
/// about, and whether an `ask` rule demands the question.
struct CommandVerdict {
    decision: Decision,
    asked: Vec<AskedPart>,
    forced: bool,
}

impl PermissionHooks {
    #[must_use]
    pub fn new(rules: PermissionRules, prompter: Box<dyn PermissionPrompter>) -> Self {
        Self {
            mode: ModeHandle::new(rules.mode),
            rules,
            prompter,
            persist: None,
            classifier: None,
            breaker: Breaker::default(),
            note: None,
            refusals: Refusals::default(),
        }
    }

    /// Refuse with the texts of `system/permissions.md`.
    #[must_use]
    pub fn with_refusals(mut self, refusals: Refusals) -> Self {
        self.refusals = refusals;
        self
    }

    /// Let `classifier` decide in `auto` mode what would otherwise be asked.
    #[must_use]
    pub fn with_classifier(mut self, classifier: Box<dyn Classifier>) -> Self {
        self.classifier = Some(classifier);
        self
    }

    /// Follow `mode` instead of a mode of its own: hooks that judge another
    /// source of calls under the same switch the panel flips.
    #[must_use]
    pub fn with_mode_handle(mut self, mode: ModeHandle) -> Self {
        self.mode = mode;
        self
    }

    #[must_use]
    pub fn with_persist(mut self, persist: PersistRule) -> Self {
        self.persist = Some(persist);
        self
    }

    /// The configured rules plus any "allow always" grants, and this
    /// session's answers. The mode in them is the starting one;
    /// [`PermissionHooks::mode`] is the live one.
    #[must_use]
    pub fn rules(&self) -> &PermissionRules {
        &self.rules
    }

    #[must_use]
    pub fn mode(&self) -> Mode {
        self.mode.get()
    }

    pub fn set_mode(&self, mode: Mode) {
        self.mode.set(mode);
    }

    /// A handle the UI keeps to switch the mode while the hooks run on the
    /// agent thread.
    #[must_use]
    pub fn mode_handle(&self) -> ModeHandle {
        self.mode.clone()
    }

    /// Whether `call` edits under `.git` in a mode that asks about it: every
    /// mode but `all`.
    fn guards_git_dir(&self, call: &ToolCall, subject: &str) -> bool {
        self.mode.get() != Mode::All && writes_git_dir(call, subject)
    }

    /// The verdict before any prompt: the rules that count in the mode
    /// (the strictest wins), then the mode's own answer and the built-in
    /// safe defaults.
    #[must_use]
    pub fn decide(&self, call: &ToolCall, ctx: &ToolContext) -> Decision {
        let subject = subject_of(call, ctx);
        let mode = self.mode.get();
        if runs_command_line(call, ctx) {
            return self.judge_command(&subject, ctx).decision;
        }
        // What git keeps under `.git` — its config, its hooks — names programs
        // that a look-only `git status` then runs, so no `allow` rule or
        // answer for the session lets an edit there through unasked. `all`
        // runs any shell command unasked anyway, so a prompt there guards
        // nothing the user has not chosen to give away.
        if self.guards_git_dir(call, &subject) {
            return match self.rule_for(call, &subject, ctx) {
                Some(Decision::Deny) => Decision::Deny,
                _ if mode == Mode::Plan => Decision::Deny,
                _ => Decision::Ask,
            };
        }

        if let Some(decision) = self.rule_for(call, &subject, ctx) {
            return decision;
        }
        let inside = inside_project(call, ctx);
        match (mode, call.name.as_str()) {
            (Mode::All, _) => Decision::Allow,
            (_, "read") if inside => Decision::Allow,
            // The panel withholds `[Run]` on a `suggest_command` card where
            // the mode or a rule forbids the command.
            _ if asks_no_one(call) => Decision::Allow,
            // Stepping, pausing or stopping a program, setting a breakpoint,
            // reading the session: the program's launch was the decision, and
            // these only move it on or look at it. `start`, and `evaluate`,
            // which can call the program's own functions, stay with the mode.
            (mode, "debug") if mode != Mode::Plan && debug_moves_only(call) => Decision::Allow,
            // A service on this machine or its network answers a fetch
            // there: a page the agent read can ask it to carry what that
            // service holds, or to change something on it, so the user sees
            // it first.
            (Mode::Plan | Mode::Edit, "fetch") if reaches_this_network(&subject) => Decision::Ask,
            (Mode::Plan | Mode::Edit, "fetch" | "web_search") => Decision::Allow,
            // The delegate is held to plan mode too, so it only reads.
            (Mode::Plan, START_SESSION_TOOL) if starts_delegate(call) => Decision::Allow,
            (Mode::Edit | Mode::Auto, "edit" | "write") if inside => Decision::Allow,
            // A query reads the web; a fetched URL can carry data out, so the
            // reviewer sees it.
            (Mode::Auto, "web_search") => Decision::Allow,
            // An MCP tool its server declares read-only passes plan mode; any
            // other asks, since only the user can tell whether it changes
            // something.
            // `edit` lets it through too, as it does the web.
            (Mode::Plan | Mode::Edit, _) if ctx.tool.mcp && ctx.tool.read_only => Decision::Allow,
            (Mode::Plan, _) if ctx.tool.mcp => Decision::Ask,
            // Plan mode asks before reading outside the project and refuses
            // what could change something.
            (Mode::Plan, "read") => Decision::Ask,
            (Mode::Plan, _) => Decision::Deny,
            _ => Decision::Ask,
        }
    }
}

impl PermissionHooks {
    /// The strictest decision among the rules that count in the mode for
    /// `call`, whose subject is `text`. An MCP tool in plan mode is held to
    /// the configured rules in full, its `allow`s included: plan mode lets
    /// it through only on the user's word, and a rule is that word given
    /// ahead of time.
    fn rule_for(&self, call: &ToolCall, text: &str, ctx: &ToolContext) -> Option<Decision> {
        if self.mode.get() == Mode::Plan && ctx.tool.mcp {
            let configured = self.rules.evaluate(&call.name, text);
            let session = self.rules.evaluate_session(&call.name, text);
            return configured.into_iter().chain(session).max();
        }
        self.rule(&call.name, text)
    }

    /// The strictest decision among the rules that count in the mode for
    /// `tool` and `text`.
    fn rule(&self, tool: &str, text: &str) -> Option<Decision> {
        let mode = self.mode.get();
        // The configured rules count in full only in `configured`, and less
        // their broad allows in `auto`; elsewhere they can only tighten. This
        // session's answers count everywhere but in `all`, which allows what
        // they would — in `auto` too: the user gave them for this session.
        if mode == Mode::Auto {
            let configured = self.rules.evaluate_narrow(tool, text);
            let session = self.rules.evaluate_session(tool, text);
            return configured.into_iter().chain(session).max();
        }
        let configured = self
            .rules
            .evaluate(tool, text)
            .filter(|d| mode == Mode::Configured || *d != Decision::Allow);
        let session = self
            .rules
            .evaluate_session(tool, text)
            .filter(|_| mode != Mode::All);
        configured.into_iter().chain(session).max()
    }

    /// Whether an `allow` rule that counts in the mode and matches `part`
    /// states where it may reach: a rule without a wildcard, which names
    /// one command whole, or one that names a place outside the project
    /// (`head /var/log/*`).
    fn allow_names_the_place(&self, part: &ShellPart) -> bool {
        let mode = self.mode.get();
        let rules = &self.rules;
        let configured = [&rules.tools, &rules.granted]
            .into_iter()
            .filter(|_| matches!(mode, Mode::Configured | Mode::Auto));
        let session = std::iter::once(&rules.session).filter(|_| mode != Mode::All);
        configured
            .chain(session)
            .flat_map(|tables| tool_tables(tables, SHELL_TOOL))
            .flatten()
            .filter(|(pattern, decision)| {
                **decision == Decision::Allow
                    && !(mode == Mode::Auto && broad_allow(SHELL_TOOL, pattern))
                    && (wildcard_match(pattern, &part.text)
                        || wildcard_match(pattern, &part.resolved))
            })
            .any(|(pattern, _)| !pattern.contains('*') || names_a_place_outside(pattern))
    }

    /// A shell command's verdict, and the parts it asks about. Each part is
    /// judged on its own, as written and with its program's path resolved;
    /// a whole-command rule can tighten a multi-part command but never
    /// loosen it, since each part must earn its own allow.
    fn judge_command(&self, command: &str, ctx: &ToolContext) -> CommandVerdict {
        let mode = self.mode.get();
        let parts = shell_parts_from(command, ctx.tool.shell, &ctx.cwd, command_start(ctx));
        let project = Project::of(&ctx.cwd);
        let mut verdict = Decision::Allow;
        let mut forced = false;
        if parts.len() > 1 {
            if let Some(whole) = self
                .rule(SHELL_TOOL, command)
                .filter(|d| *d != Decision::Allow)
            {
                forced |= whole == Decision::Ask;
                verdict = verdict.max(whole);
            }
        }
        let mut asked = Vec::new();
        for part in parts {
            let matched = self
                .rule(SHELL_TOOL, &part.text)
                .into_iter()
                .chain(self.rule(SHELL_TOOL, &part.resolved))
                .max();
            forced |= matched == Some(Decision::Ask);
            let mut reads_out = false;
            let decision = match matched {
                // A rule cannot vouch for a substitution, nor for a program
                // whose directory is unknown; the parts beside them, which a
                // rule does cover, are not dragged into it.
                Some(Decision::Allow) if part.substituted || !part.savable => Decision::Ask,
                // A wildcard rule vouches for the program, not for each path
                // it is handed: `cat *` covers `cat src/x` and `cat > notes`,
                // and a read or a write beyond the project asks unless the
                // rule names the place itself.
                Some(Decision::Allow)
                    if reaches_beyond(&part, &project) && !self.allow_names_the_place(&part) =>
                {
                    reads_out = true;
                    Decision::Ask
                }
                Some(decision) => decision,
                None if mode == Mode::All => Decision::Allow,
                // A look-only command reading beyond the project asks, as
                // the `read` tool does there, in plan mode too.
                None if !part.substituted && is_read_only_command(&part.text) => {
                    if reads_outside(&part, &project) {
                        reads_out = true;
                        Decision::Ask
                    } else {
                        Decision::Allow
                    }
                }
                // Plan mode refuses a command that could change something.
                None if mode == Mode::Plan => Decision::Deny,
                None => Decision::Ask,
            };
            if decision == Decision::Ask {
                // A rule for a read beyond the project names that one
                // command: `cat *` would let every file on the machine out.
                let scopes = if part.savable && !reads_out {
                    command_scopes(&part.resolved)
                } else {
                    Vec::new()
                };
                asked.push(AskedPart {
                    pattern: part.savable.then(|| {
                        if reads_out {
                            part.resolved.clone()
                        } else {
                            suggested_pattern(SHELL_TOOL, &part.resolved)
                        }
                    }),
                    text: part.text,
                    scopes,
                });
            }
            verdict = verdict.max(decision);
        }
        CommandVerdict {
            decision: verdict,
            asked,
            forced,
        }
    }

    /// Put a call the rules leave open to the reviewer, in `auto` mode:
    /// `None` when the user is to be asked instead — another mode, an `ask`
    /// rule that `forced` the question, a removal of a critical directory,
    /// a call too long for the reviewer to see whole, a reviewer that paused
    /// after repeated blocks or gave no verdict.
    fn review(
        &mut self,
        call: &ToolCall,
        ctx: &ToolContext,
        forced: bool,
        parts: &[AskedPart],
    ) -> Option<(ToolDecision, PermissionNote)> {
        if self.mode.get() != Mode::Auto || forced || self.breaker.paused {
            return None;
        }
        let start = command_start(ctx).unwrap_or(&ctx.cwd);
        if parts.iter().any(|p| critical_removal(&p.text, start)) {
            return None;
        }
        if !crate::classifier::shown_whole(call) {
            log::info!(
                "auto mode leaves {} to the user: too long to review",
                call.name
            );
            return None;
        }
        let verdict = self.classifier.as_mut()?.classify(call, ctx);
        // The mode may have changed while the reviewer thought; its verdict
        // then answers a question the new mode does not ask.
        if self.mode.get() != Mode::Auto {
            return Some(self.judge(call, ctx));
        }
        let reviewed = |allowed: bool, reason: &str| PermissionNote {
            reason: reason.to_string(),
            ..PermissionNote::new(DecidedBy::Reviewer, allowed)
        };
        match verdict {
            Verdict::Allow { reason } => {
                log::info!("auto mode allowed {}: {reason}", call.name);
                self.breaker.consecutive = 0;
                Some((ToolDecision::Allow, reviewed(true, &reason)))
            }
            Verdict::Block { reason } => {
                log::info!("auto mode blocked {}: {reason}", call.name);
                self.breaker.block();
                Some((
                    ToolDecision::Block {
                        reason: Refusals::with_reason(&self.refusals.reviewer_blocked, &reason),
                    },
                    reviewed(false, &reason),
                ))
            }
            Verdict::Unavailable { reason } => {
                log::warn!("auto mode could not review {}: {reason}", call.name);
                None
            }
        }
    }

    /// Record `decision` for every rule `request`'s answer stands for — the
    /// `chosen` scope when the request offers it — for the session or
    /// (`scope`) in the configuration; whether it went to the configuration.
    fn remember(
        &mut self,
        request: &PermissionRequest,
        decision: Decision,
        scope: Option<PersistScope>,
        chosen: Option<&str>,
    ) -> bool {
        let tool = rule_tool(&request.tool);
        let patterns = request.patterns_for(chosen);
        // `auto` sets a broad configured `allow` aside, so a broad scope
        // picked there lasts for the session, where it counts.
        let persists = scope.is_some()
            && request.can_persist
            && !(self.mode.get() == Mode::Auto && patterns.iter().any(|p| broad_allow(tool, p)));
        for pattern in patterns {
            match scope {
                Some(scope) if persists => {
                    self.rules.add(tool, &pattern, decision);
                    if let Some(persist) = &mut self.persist {
                        persist(tool, &pattern, decision, scope);
                    }
                }
                // "Always" not on offer here: it lasts for the session.
                _ => self.rules.add_session(tool, &pattern, decision),
            }
        }
        persists
    }
}

impl Hooks for PermissionHooks {
    fn before_tool_call(&mut self, call: &ToolCall, ctx: &ToolContext) -> ToolDecision {
        let (decision, note) = self.judge(call, ctx);
        self.note = Some(note);
        decision
    }

    /// A hook's approval spares the call the mode's question, not what the
    /// user stated: a `deny` rule still refuses it, and an `ask` rule or an
    /// edit under `.git` still asks.
    fn vet_approved(&mut self, call: &ToolCall, ctx: &ToolContext) -> ToolDecision {
        let subject = subject_of(call, ctx);
        let holds = if runs_command_line(call, ctx) {
            let verdict = self.judge_command(&subject, ctx);
            verdict.decision == Decision::Deny || verdict.forced
        } else {
            self.guards_git_dir(call, &subject)
                || matches!(
                    self.rule_for(call, &subject, ctx),
                    Some(Decision::Deny | Decision::Ask)
                )
        };
        if !holds {
            return ToolDecision::Allow;
        }
        let (decision, note) = self.judge(call, ctx);
        self.note = Some(note);
        decision
    }

    fn take_permission(&mut self) -> Option<PermissionNote> {
        self.note.take()
    }
}

impl PermissionHooks {
    /// The decision on `call`, and who made it.
    fn judge(&mut self, call: &ToolCall, ctx: &ToolContext) -> (ToolDecision, PermissionNote) {
        match self.decide(call, ctx) {
            Decision::Allow => (
                ToolDecision::Allow,
                PermissionNote::new(DecidedBy::Rules, true),
            ),
            Decision::Deny if self.mode.get() == Mode::Plan => (
                ToolDecision::Block {
                    reason: self.refusals.plan_mode.clone(),
                },
                PermissionNote::new(DecidedBy::Plan, false),
            ),
            Decision::Deny => (
                ToolDecision::Block {
                    reason: self.refusals.rule_denied.clone(),
                },
                PermissionNote::new(DecidedBy::Rules, false),
            ),
            Decision::Ask => {
                let subject = subject_of(call, ctx);
                let command_line = runs_command_line(call, ctx);
                let (parts, forced) = if command_line {
                    let verdict = self.judge_command(&subject, ctx);
                    (verdict.asked, verdict.forced)
                } else {
                    (
                        Vec::new(),
                        self.rule_for(call, &subject, ctx) == Some(Decision::Ask)
                            || self.guards_git_dir(call, &subject),
                    )
                };
                if let Some(judged) = self.review(call, ctx, forced, &parts) {
                    return judged;
                }
                // A rule outliving this call is an answer given without seeing
                // the calls it will cover, so it is on offer only where it
                // states enough to trust: not for a command that destroys what
                // it touches, nor for one that runs some other program a rule
                // for it would vouch for blindly. A bundle's parts are picked
                // apart and each gets a rule of its own, so any part failing
                // either test withholds it from the whole line.
                // An edit under `.git` asks every time, so no answer outlasts it.
                // Keys typed into a program the shell runs, or that edit the
                // line unseen, are read by no check: the same keys mean
                // something else each time, so each send is answered alone.
                // So is a message to another agent: what it asks for is in
                // its text, which no rule reads.
                let destructive = parts.iter().any(|p| destructive_command(&p.text))
                    || self.guards_git_dir(call, &subject)
                    || (call.name == "terminals" && !command_line)
                    || call.name == "send_message";
                let delegating = parts.iter().any(|p| delegating_command(&p.text));
                // In plan mode an MCP tool counts its configured `allow`, so
                // a lasting answer about one is worth keeping there too.
                let mode = self.mode.get();
                let mut can_persist = (matches!(mode, Mode::Configured | Mode::Auto)
                    || (mode == Mode::Plan && ctx.tool.mcp))
                    && self.persist.is_some()
                    && !destructive
                    && !delegating
                    // A whole-command `ask` rule can ask about a command
                    // whose every part is settled, which leaves no part, and
                    // so no rule, to record.
                    && (!command_line || parts.iter().any(|p| p.pattern.is_some()));
                // A destructive call is allowed once at a time; `all` is the
                // mode that lets a run through without asking. Denying for the
                // session stays on offer: it trusts nothing.
                let can_allow_session = !destructive;
                let suggested = if command_line {
                    parts
                        .iter()
                        .filter_map(|p| p.pattern.clone())
                        .collect::<Vec<_>>()
                        .join(", ")
                } else if ctx.tool.mcp {
                    // An answer about a server's tool is about the tool.
                    "*".to_string()
                } else {
                    suggested_pattern(&call.name, &subject)
                };
                // A line typed at a prompt is a `shell` command: asked about
                // as one, and its answer recorded as a `shell` rule.
                let tool = if command_line {
                    SHELL_TOOL.to_string()
                } else {
                    call.name.clone()
                };
                // `auto` sets a broad configured `allow` aside, so one saved
                // from here would never count in it: such an answer lasts
                // for the session instead, where it does.
                let broad = if command_line {
                    parts
                        .iter()
                        .filter_map(|p| p.pattern.as_deref())
                        .any(|pattern| broad_allow(&tool, pattern))
                } else {
                    broad_allow(&tool, &suggested)
                };
                if mode == Mode::Auto && broad {
                    can_persist = false;
                }
                // What the user may pick instead of the suggested rule: for
                // one command, or a file tool's path. A bundle keeps a rule
                // per part, an MCP tool is trusted whole.
                let scopes = match parts.as_slice() {
                    [part] if command_line => part.scopes.clone(),
                    _ if command_line || ctx.tool.mcp => Vec::new(),
                    _ if matches!(call.name.as_str(), "read" | "edit" | "write") => {
                        file_scopes(&subject)
                    }
                    _ => Vec::new(),
                };
                // A command is offered as suggested; a file with its folder,
                // the narrowest rule that spares asking about its neighbours.
                let preferred_scope = if command_line {
                    scopes.iter().position(|s| *s == suggested).unwrap_or(0)
                } else {
                    usize::from(scopes.len() > 1)
                };
                let request = PermissionRequest {
                    tool,
                    suggested_pattern: suggested,
                    subject,
                    call: call.clone(),
                    can_persist,
                    can_allow_session,
                    parts,
                    scopes,
                    preferred_scope,
                };
                let PermissionReply { answer, scope } =
                    self.prompter.ask_scoped(&request, ctx.withdrawn.as_ref());
                let scope = scope.as_deref();
                // Allowing what the paused reviewer sent to the user hands
                // the decisions back to it.
                if matches!(
                    answer,
                    PermissionAnswer::AllowOnce
                        | PermissionAnswer::AllowSession
                        | PermissionAnswer::AllowAlways
                        | PermissionAnswer::AllowAlwaysGlobal
                ) {
                    self.breaker = Breaker::default();
                }
                let attended = self.prompter.attended();
                let user = |allowed: bool, lasting: Lasting| {
                    if attended {
                        PermissionNote {
                            lasting: Some(lasting),
                            ..PermissionNote::new(DecidedBy::User, allowed)
                        }
                    } else {
                        PermissionNote::new(DecidedBy::Unattended, allowed)
                    }
                };
                match answer {
                    PermissionAnswer::AllowOnce => (ToolDecision::Allow, user(true, Lasting::Once)),
                    // An answer outlasting the call when none was on offer
                    // stands for this call only.
                    PermissionAnswer::AllowSession if !can_allow_session => {
                        (ToolDecision::Allow, user(true, Lasting::Once))
                    }
                    PermissionAnswer::AllowSession => {
                        self.remember(&request, Decision::Allow, None, scope);
                        (ToolDecision::Allow, user(true, Lasting::Session))
                    }
                    PermissionAnswer::AllowAlways => {
                        let persisted = self.remember(
                            &request,
                            Decision::Allow,
                            Some(PersistScope::Project),
                            scope,
                        );
                        let lasting = if persisted {
                            Lasting::Project
                        } else {
                            Lasting::Session
                        };
                        (ToolDecision::Allow, user(true, lasting))
                    }
                    PermissionAnswer::AllowAlwaysGlobal => {
                        let persisted = self.remember(
                            &request,
                            Decision::Allow,
                            Some(PersistScope::Global),
                            scope,
                        );
                        let lasting = if persisted {
                            Lasting::Global
                        } else {
                            Lasting::Session
                        };
                        (ToolDecision::Allow, user(true, lasting))
                    }
                    PermissionAnswer::Deny => (
                        ToolDecision::Block {
                            reason: self.refusals.user_denied.clone(),
                        },
                        user(false, Lasting::Once),
                    ),
                    PermissionAnswer::DenySession => {
                        self.remember(&request, Decision::Deny, None, scope);
                        (
                            ToolDecision::Block {
                                reason: self.refusals.user_denied_session.clone(),
                            },
                            user(false, Lasting::Session),
                        )
                    }
                    PermissionAnswer::DenyWithReason(reason) => (
                        ToolDecision::Block {
                            reason: Refusals::with_reason(
                                &self.refusals.user_denied_reason,
                                &reason,
                            ),
                        },
                        if attended {
                            PermissionNote {
                                reason,
                                ..user(false, Lasting::Once)
                            }
                        } else {
                            user(false, Lasting::Once)
                        },
                    ),
                }
            }
        }
    }
}

/// The text rules are matched against: the command for `shell`, the
/// project-relative path for file tools, empty otherwise.
#[must_use]
pub fn subject_of(call: &ToolCall, ctx: &ToolContext) -> String {
    match call.name.as_str() {
        SHELL_TOOL => call.arguments["command"].as_str().unwrap_or("").to_string(),
        // A line typed at a prompt is the command it runs; any other `send`
        // shows the terminal and all it types, keys too, since each such
        // call is answered on its own.
        "terminals" if ctx.tool.typed_at_prompt => call.arguments["input"]
            .as_str()
            .unwrap_or("")
            .trim_end_matches('\n')
            .to_string(),
        "terminals" => {
            let arg = |key: &str| call.arguments[key].as_str().unwrap_or("");
            let action = call.arguments["action"].as_str().unwrap_or("list");
            let mut subject = format!("{action} {}", arg("session").trim());
            if action == "send" {
                let keys = match &call.arguments["keys"] {
                    Value::Array(keys) => keys.iter().filter_map(Value::as_str).collect(),
                    Value::String(key) => vec![key.as_str()],
                    _ => Vec::new(),
                };
                subject.push_str(": ");
                subject.push_str(&arg("input").escape_debug().to_string());
                for key in keys {
                    subject.push_str(&format!(" [{key}]"));
                }
            }
            subject.trim_end().to_string()
        }
        // Whom it goes to and all it says: `info 1a2b3c4d: text`.
        "send_message" => {
            let arg = |key: &str| match &call.arguments[key] {
                Value::String(text) => text.trim().to_string(),
                Value::Null => String::new(),
                other => other.to_string(),
            };
            format!(
                "{} {}: {}",
                arg("kind"),
                arg("to"),
                arg("text").escape_debug()
            )
        }
        "read" | "edit" | "write" => {
            let raw = call.arguments["path"].as_str().unwrap_or("");
            real_relative_to_project(raw, &ctx.cwd)
        }
        "fetch" => call.arguments["url"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_string(),
        "web_search" => call.arguments["query"].as_str().unwrap_or("").to_string(),
        // What runs: `start debug-server`, `start src/main.py` (the file as
        // the file tools give it), `evaluate len(items)`; the bare action
        // otherwise.
        "debug" => {
            let arg = |key: &str| call.arguments[key].as_str().unwrap_or("").trim();
            let action = arg("action");
            let what = match action {
                // The parameters change what the command runs, so they are
                // part of what is judged: `start debug-server port=9000`.
                "start" if !arg("command").is_empty() => {
                    let mut what = arg("command").to_string();
                    if let Some(params) = call.arguments["params"].as_object() {
                        let mut params: Vec<_> = params.iter().collect();
                        params.sort_by(|a, b| a.0.cmp(b.0));
                        for (name, value) in params {
                            let value = match value {
                                Value::String(text) => text.clone(),
                                other => other.to_string(),
                            };
                            let plain = !value.is_empty()
                                && !value
                                    .chars()
                                    .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '\\'));
                            if plain {
                                what.push_str(&format!(" {name}={value}"));
                            } else {
                                what.push_str(&format!(" {name}={value:?}"));
                            }
                        }
                    }
                    what
                }
                "start" if !arg("file").is_empty() => relative_to_project(arg("file"), &ctx.cwd),
                "evaluate" => arg("expression").replace('\n', " "),
                _ => String::new(),
            };
            if what.is_empty() {
                action.to_string()
            } else {
                format!("{action} {what}")
            }
        }
        // Whom the work goes to and all it asks: `explorer: find the
        // parser`; a fork, which runs this session's own agent, as `fork:`,
        // with what its copy keeps in full.
        START_SESSION_TOOL => {
            let prompt = text_arg(call, "prompt").escape_debug().to_string();
            if text_arg(call, "context") == "fork" {
                match text_arg(call, "focus") {
                    focus if focus.is_empty() => format!("fork: {prompt}"),
                    focus => format!("fork: {prompt} (focus: {})", focus.escape_debug()),
                }
            } else {
                format!("{}: {prompt}", text_arg(call, "agent"))
            }
        }
        "skill" => text_arg(call, "name"),
        // A server's tool takes arguments termide knows nothing of, so the
        // card shows them all, and a rule matches the tool as a whole.
        _ if ctx.tool.mcp => match &call.arguments {
            Value::Object(map) if !map.is_empty() => call.arguments.to_string(),
            _ => String::new(),
        },
        _ => match &call.arguments {
            Value::Object(map) => map
                .values()
                .find_map(Value::as_str)
                .unwrap_or("")
                .to_string(),
            _ => String::new(),
        },
    }
}

/// The string argument `key` of `call`, trimmed; empty when absent.
fn text_arg(call: &ToolCall, key: &str) -> String {
    call.arguments[key]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_string()
}

fn relative_to_project(raw: &str, cwd: &Path) -> String {
    let path = Path::new(raw);
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    };
    let normalized = normalize(&absolute);
    match normalized.strip_prefix(normalize(cwd)) {
        Ok(relative) if !relative.as_os_str().is_empty() => relative.to_string_lossy().into_owned(),
        Ok(_) => ".".to_string(),
        Err(_) => normalized.to_string_lossy().into_owned(),
    }
}

/// [`relative_to_project`] for the file a file tool acts on, with symlinks
/// resolved: the file the system opens, which a link in the project (`docs`
/// pointing at the home directory) may put outside it, or a link to `.env`
/// may hide from the rule that guards it. A path outside the project that
/// stays outside keeps the spelling it was given (`/etc/hosts`, not the
/// `/private/etc/hosts` macOS resolves it to).
fn real_relative_to_project(raw: &str, cwd: &Path) -> String {
    let real = real_path(&cwd.join(raw));
    match real.strip_prefix(real_path(cwd)) {
        Ok(relative) if !relative.as_os_str().is_empty() => relative.to_string_lossy().into_owned(),
        Ok(_) => ".".to_string(),
        Err(_) => {
            let lexical = relative_to_project(raw, cwd);
            if Path::new(&lexical).is_absolute() {
                lexical
            } else {
                real.to_string_lossy().into_owned()
            }
        }
    }
}

/// `path` as the file system resolves it, symlinks included, so far as it
/// exists; the part that does not yet exist (a file to create) is appended
/// as written. A `..` steps out of what the link before it points at, as
/// the system's own lookup does.
fn real_path(path: &Path) -> std::path::PathBuf {
    let mut out = std::path::PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            std::path::Component::Normal(name) => {
                out.push(name);
                // Each existing prefix is made real before the next step, so
                // a `..` after a link leaves its target, not the link.
                if let Ok(real) = dunce::canonicalize(&out) {
                    out = real;
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Where a project lies, as real paths: its directory and, when that is
/// the top of a git worktree, the other worktrees of the same repository,
/// which hold the same project.
#[derive(Debug)]
struct Project {
    roots: Vec<std::path::PathBuf>,
}

impl Project {
    fn of(dir: &Path) -> Self {
        let top = real_path(dir);
        let mut roots = vec![top.clone()];
        roots.extend(worktrees(&top).into_iter().filter(|w| *w != top));
        Self { roots }
    }

    /// Whether the real path `path` lies in the project.
    fn holds(&self, path: &Path) -> bool {
        self.roots.iter().any(|root| path.starts_with(root))
    }
}

/// The most worktrees of a repository [`worktrees`] reads.
const MAX_WORKTREES: usize = 64;

/// The worktrees, as real paths, of the repository whose worktree `top` (a
/// real path) is the top of; none when it is not one. A worktree counts
/// only when git's record of it and its own `.git` point at each other, so
/// a line written into `.git/worktrees` alone names no directory; nor does
/// one holding the home directory.
fn worktrees(top: &Path) -> Vec<std::path::PathBuf> {
    let gitdir_of = |worktree: &Path| -> Option<std::path::PathBuf> {
        let dot = worktree.join(".git");
        if dot.is_dir() {
            return Some(real_path(&dot));
        }
        let text = std::fs::read_to_string(&dot).ok()?;
        let target = text.trim().strip_prefix("gitdir:")?.trim();
        Some(real_path(&worktree.join(target)))
    };
    let Some(gitdir) = gitdir_of(top) else {
        return Vec::new();
    };
    let common = match std::fs::read_to_string(gitdir.join("commondir")) {
        Ok(text) => real_path(&gitdir.join(text.trim())),
        Err(_) => gitdir,
    };
    let home = home().map(|h| real_path(&h));
    let mut found = Vec::new();
    let mut consider = |worktree: std::path::PathBuf, record: &Path| {
        let holds_home = home.as_deref().is_some_and(|h| h.starts_with(&worktree));
        if !holds_home && gitdir_of(&worktree).as_deref() == Some(record) {
            found.push(worktree);
        }
    };
    if common.file_name().is_some_and(|n| n == ".git") {
        if let Some(main) = common.parent() {
            consider(main.to_path_buf(), &common);
        }
    }
    let Ok(entries) = std::fs::read_dir(common.join("worktrees")) else {
        return found;
    };
    for entry in entries.flatten().take(MAX_WORKTREES) {
        let record = real_path(&entry.path());
        let Ok(text) = std::fs::read_to_string(record.join("gitdir")) else {
            continue;
        };
        if let Some(worktree) = Path::new(text.trim()).parent() {
            consider(real_path(worktree), &record);
        }
    }
    found
}

/// Resolve `.` and `..` lexically; the file need not exist.
fn normalize(path: &Path) -> std::path::PathBuf {
    let mut out = std::path::PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Whether `call` edits or writes a file under a `.git` directory, or the
/// `.git` file of a worktree, its `subject` being the real path. The match
/// ignores case, which file systems such as macOS's ignore too.
fn writes_git_dir(call: &ToolCall, subject: &str) -> bool {
    matches!(call.name.as_str(), "edit" | "write")
        && Path::new(subject)
            .components()
            .any(|c| c.as_os_str().eq_ignore_ascii_case(".git"))
}

/// Whether the file `call` acts on lies in the project, another worktree
/// of its repository included.
fn inside_project(call: &ToolCall, ctx: &ToolContext) -> bool {
    let subject = subject_of(call, ctx);
    (!Path::new(&subject).is_absolute() && !subject.starts_with(".."))
        || Project::of(&ctx.cwd).holds(&real_path(&ctx.cwd.join(&subject)))
}

/// Whether `url` names this machine or a private network: a loopback,
/// private, link-local or unspecified address in any of the forms a browser
/// reads (`127.1`, `0x7f000001`, `[::ffff:10.0.0.1]`), `localhost`, a name
/// under a local-only domain, or a single label, which a resolver completes
/// from the local search domains. A public name that resolves to such an
/// address is not caught: the name is all there is to judge before the
/// fetch. The fetch tool holds each redirect it follows to the same rule.
#[must_use]
pub fn reaches_this_network(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or(rest);
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = match host_port.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(v6),
        None => host_port.split(':').next().unwrap_or(host_port),
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return false;
    }
    if let Ok(ip) = host.parse::<std::net::Ipv6Addr>() {
        return local_ip(std::net::IpAddr::V6(ip));
    }
    if let Some(v4) = browser_ipv4(&host) {
        return local_ip(std::net::IpAddr::V4(v4));
    }
    const LOCAL_DOMAINS: [&str; 6] = [
        "localhost",
        "local",
        "internal",
        "lan",
        "home.arpa",
        "intranet",
    ];
    !host.contains('.')
        || LOCAL_DOMAINS
            .iter()
            .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")))
}

fn local_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                // Shared address space (carrier-grade NAT), and 0.0.0.0/8.
                || (a == 100 && (64..128).contains(&b))
                || a == 0
        }
        std::net::IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return local_ip(std::net::IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            v6.is_loopback()
                || v6.is_unspecified()
                // Unique local fc00::/7 and link-local fe80::/10.
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80
        }
    }
}

/// An IPv4 address as a browser reads a host: one to four parts, each
/// decimal, octal (leading `0`) or hex (`0x`), the last filling the bytes
/// left, so `127.1` and `2130706433` are `127.0.0.1`.
fn browser_ipv4(host: &str) -> Option<std::net::Ipv4Addr> {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let mut numbers = Vec::with_capacity(parts.len());
    for part in &parts {
        let (digits, radix) = if let Some(hex) = part.strip_prefix("0x") {
            (hex, 16)
        } else if part.len() > 1 && part.starts_with('0') {
            (&part[1..], 8)
        } else {
            (*part, 10)
        };
        let n = if digits.is_empty() {
            0
        } else {
            u64::from_str_radix(digits, radix).ok()?
        };
        numbers.push(n);
    }
    let (last, head) = numbers.split_last()?;
    if head.iter().any(|&n| n > 255) || *last >= 1u64 << (8 * (5 - numbers.len())) {
        return None;
    }
    let mut value = *last;
    for (i, &n) in head.iter().enumerate() {
        value += n << (8 * (3 - i));
    }
    u32::try_from(value).ok().map(std::net::Ipv4Addr::from)
}

/// Pattern offered when the user allows a call for longer than once: the
/// command's leading words for `shell`, the exact path for file tools.
#[must_use]
pub fn suggested_pattern(tool: &str, subject: &str) -> String {
    match tool {
        // Trust a site, not one page of it.
        "fetch" => {
            return match subject.split_once("://") {
                Some((scheme, rest)) => {
                    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
                    format!("{scheme}://{host}/*")
                }
                None => "*".to_string(),
            };
        }
        // A query is never repeated word for word.
        "web_search" => return "*".to_string(),
        // Trust an agent — or forks of this session — with the work handed
        // to it, not one piece of work: a request is never repeated word for
        // word.
        START_SESSION_TOOL => {
            return match subject.split_once(": ") {
                Some((agent, _)) if !agent.is_empty() => format!("{agent}: *"),
                _ => "*".to_string(),
            };
        }
        _ => {}
    }
    if tool != SHELL_TOOL {
        return if subject.is_empty() {
            "*".to_string()
        } else {
            subject.to_string()
        };
    }
    let parts = split_shell(subject);
    let first = parts.parts.first().map_or(subject, |p| p.as_str());
    let words: Vec<&str> = first.split_whitespace().collect();
    let Some((&head, args)) = words.split_first() else {
        return "*".to_string();
    };
    // A rule for every `find` would cover `find -delete` and `find -exec`.
    if runs_through_options(head) {
        return first.trim().to_string();
    }
    if !SUBCOMMAND_TOOLS.contains(&head) {
        return format!("{head} *");
    }
    match args.first() {
        Some(sub) if !sub.starts_with('-') => format!("{head} {sub} *"),
        None => format!("{head} *"),
        // `git -C dir status`: the rule keeps git's options and its
        // subcommand, since `git *` would cover every push and clean.
        Some(_) => {
            let lead = args.len() - skip_git_globals(args).len();
            match args.get(lead) {
                Some(_) if head == "git" => format!("{} *", words[..=lead + 1].join(" ")),
                // Another program's options may take values, which leaves
                // its subcommand unknown: the rule names the command whole.
                _ => first.trim().to_string(),
            }
        }
    }
}

/// Programs whose first word picks what they do, so that a rule trusts one
/// of their subcommands rather than all of them.
const SUBCOMMAND_TOOLS: [&str; 20] = [
    "git",
    "cargo",
    "npm",
    "pnpm",
    "yarn",
    "go",
    "docker",
    "kubectl",
    "make",
    "python",
    "pip",
    "uv",
    "brew",
    "gh",
    "rustup",
    "bun",
    "deno",
    "helm",
    "terraform",
    "systemctl",
];

/// How far a rule about one shell command may reach, narrow to broad: the
/// command itself, its subcommand for a program with subcommands, or the
/// program for one without, unless the program hands its arguments on to
/// another or acts as another account. Empty when there is nothing to
/// choose.
#[must_use]
pub fn command_scopes(command: &str) -> Vec<String> {
    let command = command.trim();
    let mut words = command.split_whitespace();
    let Some(head) = words.next() else {
        return Vec::new();
    };
    let mut scopes = vec![command.to_string()];
    if SUBCOMMAND_TOOLS.contains(&head) {
        let subcommand = suggested_pattern(SHELL_TOOL, command);
        if subcommand.ends_with(" *") && subcommand != format!("{head} *") {
            scopes.push(subcommand);
        }
    } else if !runs_through_options(head)
        && !delegating_command(&format!("{head} x"))
        && !destructive_command(&format!("{head} x"))
    {
        scopes.push(format!("{head} *"));
    }
    scopes.dedup();
    if scopes.len() < 2 {
        Vec::new()
    } else {
        scopes
    }
}

/// How far a rule about one file may reach, narrow to broad: the file, its
/// nearest folders, and inside the project the whole project (`./**`).
/// Outside it the ladder stops short of the home directory and of what
/// holds it. Empty when there is nothing to choose.
#[must_use]
pub fn file_scopes(path: &str) -> Vec<String> {
    const FOLDERS: usize = 3;
    if path.is_empty() {
        return Vec::new();
    }
    let file = Path::new(path);
    let inside = !file.is_absolute() && !path.starts_with("..");
    let home = home();
    let mut scopes = vec![path.to_string()];
    for dir in file.ancestors().skip(1).take(FOLDERS) {
        let shown = dir.to_string_lossy();
        if shown.is_empty() || shown == "/" {
            break;
        }
        if !inside && home.as_deref().is_some_and(|home| home.starts_with(dir)) {
            break;
        }
        scopes.push(format!("{}/**", shown.trim_end_matches('/')));
    }
    if inside {
        scopes.push("./**".to_string());
    }
    if scopes.len() < 2 {
        Vec::new()
    } else {
        scopes
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod prompter_tests {
    use super::*;
    use crate::message::ToolCall;
    use serde_json::json;

    fn request() -> PermissionRequest {
        PermissionRequest {
            tool: "shell".into(),
            subject: "git push".into(),
            call: ToolCall {
                id: "c".into(),
                name: "shell".into(),
                arguments: json!({ "command": "git push" }),
                extra_content: None,
            },
            suggested_pattern: "git push *".into(),
            can_persist: true,
            can_allow_session: true,
            parts: Vec::new(),
            scopes: Vec::new(),
            preferred_scope: 0,
        }
    }

    #[test]
    fn answer_travels_back_and_abort_denies() {
        let cancel = CancelToken::new();
        let (mut prompter, rx) = permission_channel(cancel.clone());

        let worker = std::thread::spawn({
            let request = request();
            move || prompter.ask(&request)
        });
        let envelope = rx.recv().unwrap();
        assert_eq!(envelope.id, 1);
        assert_eq!(envelope.request.subject, "git push");
        envelope
            .reply
            .send(PermissionAnswer::AllowSession.into())
            .unwrap();
        assert_eq!(worker.join().unwrap(), PermissionAnswer::AllowSession);

        let (mut prompter, rx) = permission_channel(cancel.clone());
        let worker = std::thread::spawn({
            let request = request();
            move || prompter.ask(&request)
        });
        let _pending = rx.recv().unwrap();
        cancel.cancel();
        assert_eq!(worker.join().unwrap(), PermissionAnswer::Deny);
    }

    #[test]
    fn dropped_panel_denies() {
        let (mut prompter, rx) = permission_channel(CancelToken::new());
        drop(rx);
        assert_eq!(prompter.ask(&request()), PermissionAnswer::Deny);
    }

    #[test]
    fn a_delegates_request_names_it_and_ends_with_its_task() {
        let (panel, rx) = permission_channel(CancelToken::new());
        let mut delegate = panel.for_delegate("search", CancelToken::new());
        let worker = std::thread::spawn(move || delegate.ask(&request()));
        let envelope = rx.recv().unwrap();
        assert_eq!(envelope.delegate.as_deref(), Some("search"));
        envelope
            .reply
            .send(PermissionAnswer::AllowOnce.into())
            .unwrap();
        assert_eq!(worker.join().unwrap(), PermissionAnswer::AllowOnce);

        // The task stopped, the panel's run did not: the card is withdrawn.
        let stop = CancelToken::new();
        let mut delegate = panel.for_delegate("search", stop.clone());
        let worker = std::thread::spawn(move || delegate.ask(&request()));
        let envelope = rx.recv().unwrap();
        stop.cancel();
        assert_eq!(worker.join().unwrap(), PermissionAnswer::Deny);
        assert!(envelope.withdrawn.is_cancelled());
    }
}

#[cfg(test)]
mod granted_tests {
    use super::*;

    #[test]
    fn granted_rules_count_beside_the_configured_ones_and_stay_out_of_the_file() {
        let mut rules = PermissionRules::default();
        rules.add("shell", "rm *", Decision::Deny);
        add_rule(&mut rules.granted, "shell", "cargo *", Decision::Allow);
        add_rule(&mut rules.granted, "shell", "*", Decision::Allow);
        assert_eq!(rules.evaluate("shell", "cargo test"), Some(Decision::Allow));
        // The strictest still wins.
        assert_eq!(rules.evaluate("shell", "rm -rf x"), Some(Decision::Deny));
        assert_eq!(
            rules.evaluate_narrow("shell", "cargo test"),
            Some(Decision::Allow)
        );
        let text = toml::to_string(&rules).unwrap();
        assert!(!text.contains("cargo"), "{text}");
    }
}
