//! Configuration structures for termide settings.

use serde::{Deserialize, Serialize};

use crate::defaults;

/// Icon rendering mode for panel titles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IconMode {
    /// Auto-detect based on terminal capabilities
    #[default]
    Auto,
    /// Force emoji icons
    Emoji,
    /// Unicode-only mode (no emoji, no arrows)
    Unicode,
}
use crate::keybindings::{
    DatabaseKeybindings, EditorKeybindings, FileManagerKeybindings, GitDiffKeybindings,
    GitLogKeybindings, GitStatusKeybindings, GlobalKeybindings, TerminalKeybindings,
    ViewerKeybindings,
};

/// The context window used when `[ai] context_window_fallback` is unset and
/// the provider does not report a model's window.
pub const DEFAULT_CONTEXT_WINDOW_FALLBACK: u64 = 32_000;

/// Application configuration with nested sections.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// General application settings
    pub general: GeneralSettings,

    /// The menus of the menu bar: which are shown, in what order
    pub menu: MenuSettings,

    /// Editor settings
    pub editor: EditorSettings,

    /// File manager settings
    pub file_manager: FileManagerSettings,

    /// Git status panel settings
    pub git_status: GitStatusSettings,

    /// Git diff panel settings
    pub git_diff: GitDiffSettings,

    /// Git log panel settings
    pub git_log: GitLogSettings,

    /// Database viewer panel settings
    pub database: DatabaseSettings,

    /// File viewer panels (binary hex, markdown) settings
    pub viewer: ViewerSettings,

    /// Terminal panel settings
    pub terminal: TerminalSettings,

    /// LSP settings
    pub lsp: LspSettings,

    /// Debugger settings: how each debugger is started. What to debug is
    /// in `commands.toml`.
    pub debug: DebugSettings,

    /// Logging settings
    pub logging: LoggingSettings,

    /// VFS (network filesystem) settings
    pub vfs: VfsSettings,

    /// Password vault settings
    pub vault: VaultSettings,

    /// Syntax-highlighting settings (custom keyword languages)
    pub highlight: HighlightSettings,

    /// AI settings (model access and the coding agent panel).
    pub ai: AiSettings,

    /// Plugin switches and settings, by plugin name. The plugins themselves
    /// live in the global plugins directory, never in config.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub plugins: std::collections::BTreeMap<String, crate::PluginSettings>,
}

/// AI settings: the connections to models and what the agent may do.
///
/// A connection (`[ai.connections.<name>]`) is one endpoint and model, or a
/// CLI agent; everything else here applies whichever one a session runs on.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSettings {
    /// The connection new sessions start on. Empty, or naming none that
    /// exists, falls back to the first by name.
    pub connection: String,

    /// The connections, by name.
    #[serde(deserialize_with = "map_with_removals")]
    pub connections: std::collections::BTreeMap<String, Connection>,

    /// Upper bound on the model's output tokens per turn (one response). Zero
    /// or a negative number sets no bound and leaves the length to the model.
    pub max_tokens_per_turn: i64,

    /// The reasoning level new sessions ask for (`off` through `max`); a
    /// model that lacks it gets the nearest one it has. The older
    /// `prefer_reasoning = true | false` reads as `high` or `off`.
    #[serde(alias = "prefer_reasoning", deserialize_with = "reasoning_level")]
    pub reasoning: termide_agent_core::ThinkingLevel,

    /// Permission rules: a mode (`auto` unless the file names another)
    /// plus one `pattern = decision` table per tool.
    pub permissions: termide_agent_core::PermissionRules,

    /// `[ai.auto_reviewer]`: the model that reviews calls in `auto` mode.
    /// Left empty, the model the session runs on reviews.
    pub auto_reviewer: SideModel,

    /// `[ai.subagents]`: where the agents a session delegates to with `start_session`
    /// run, unless its connection names its own. Left empty, on the session's
    /// connection.
    pub subagents: SideModel,

    /// `[ai.agents.<name>]`: where the user routes an agent — a connection, a
    /// model and a reasoning level — over what its `AGENT.md` says. The
    /// user's file only: a project's may not route its agents.
    #[serde(
        deserialize_with = "map_with_removals",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    pub agents: std::collections::BTreeMap<String, AgentRoute>,

    /// `[ai.goal_judge]`: the model that judges whether a `/goal` is reached.
    /// Left empty, the model the session runs on. termide's own loop only: a
    /// CLI agent's session is judged by the agent, which holds the
    /// conversation.
    pub goal_judge: SideModel,

    /// `[ai.handoff]`: the model that writes a `/handoff` brief. Left empty,
    /// the model the session runs on; termide's own loop only, as for
    /// `goal_judge`.
    pub handoff: SideModel,

    /// Context compaction policy.
    pub compaction: termide_agent_core::CompactionPolicy,

    /// When the transcript folds reasoning and tool calls to their one-line
    /// headline (the answer always shows in full).
    pub fold_blocks: FoldBlocks,

    /// The web tools (`fetch`, `web_search`).
    pub web: WebSettings,

    /// The `recall` tool: its sources' time limits and its solver.
    pub recall: RecallSettings,

    /// Ring the terminal bell when an agent panel waits for the user out of
    /// sight: a permission or question card, or a long run that finished.
    pub bell_on_attention: bool,

    /// What a run that stops on a usage or rate limit, or on an outage that
    /// outlasted the quick retries, does: `ask` what to do, `wait` for the
    /// limit's reset (or back off) and try again, or `stop`.
    pub on_limit: termide_agent_core::LimitPolicy,

    /// How many terminal sessions (`shell` with `session` or `background`)
    /// an agent session may have open at once.
    pub max_terminal_sessions: usize,

    /// How many messages the agents of the panels may pass one another —
    /// `send_message`, a fork, a background task's answer — before the
    /// user writes again. Past it the agent asks the user whether to allow
    /// as many more; zero sets no limit. Open panels take a change at once.
    pub max_agent_messages: u32,
}

/// One connection to a model: the wire protocol or CLI agent, where it
/// listens, the key and the model. The API key comes from the variable
/// `api_key_env` names or from the password vault, under the connection's
/// name, so the config file never holds a secret.
///
/// Only what a connection sets is written: a new one is a table the
/// defaults do not have, so the diff-against-defaults save would otherwise
/// write every field, the ones its provider ignores included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Connection {
    /// `openai_compatible` (omlx, llama.cpp, OpenAI, OpenRouter and most
    /// gateways), `anthropic_compatible` (the Messages API), or a CLI agent
    /// driven over ACP: `claude_code`, `codex`, `gemini_cli`. Read trimmed
    /// and lowercased, so every comparison sees one spelling.
    #[serde(deserialize_with = "provider_name")]
    pub provider: String,
    /// Base URL including the API prefix, e.g. `http://127.0.0.1:10000/v1`.
    /// For `anthropic_compatible` it is left at the default unless a gateway
    /// is used.
    #[serde(skip_serializing_if = "agent_defaults::is_base_url")]
    pub base_url: String,
    /// Model id as the endpoint expects it; for a CLI agent, the model to
    /// pre-select on its own login.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model: String,
    /// A CLI agent's reasoning level to pre-select in each new session, as
    /// the agent names it (Claude Code's `low` … `max`); empty leaves the
    /// agent's own. A level the session's model does not offer is skipped,
    /// and a resumed session keeps the level its log records.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reasoning: String,
    /// Environment variable holding the API key; empty for local servers
    /// and for a key kept in the password vault.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub api_key_env: String,
    /// Fallback context window in tokens, used only when the provider does
    /// not report a model's window. Unset falls back to
    /// [`DEFAULT_CONTEXT_WINDOW_FALLBACK`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window_fallback: Option<u64>,
    /// A CLI agent's context window, in tokens, when it is to be smaller
    /// than the model's: the agent compacts its conversation at it. Claude
    /// Code takes it as `CLAUDE_CODE_AUTO_COMPACT_WINDOW` (at least
    /// [`CLAUDE_CODE_MIN_CONTEXT_LIMIT`]), Codex as `model_context_window`;
    /// Gemini CLI has no such setting. Unset leaves the agent's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window_limit: Option<u64>,
    /// Where the agents this one delegates to with `start_session` run, over
    /// `[ai.subagents]`: a connection and a model of it, or a connection's
    /// bare name. Unset leaves it to `[ai.subagents]`. A subagent runs the
    /// built-in loop or a copy of Claude Code, so not Codex or Gemini CLI.
    #[serde(
        skip_serializing_if = "SideModel::is_unset",
        serialize_with = "SideModel::serialize_compact"
    )]
    pub subagents: SideModel,
    /// How many requests the connection serves at once across the termide
    /// process — the panels' agents, their subagents and side calls — the
    /// rest waiting their turn; 0 sets no limit. A local server usually runs
    /// one at a time (or llama.cpp's `--parallel` many).
    #[serde(skip_serializing_if = "is_zero")]
    pub max_concurrent_requests: u32,
    /// How many tokens one model call may spend reasoning before the loop
    /// cuts it and asks again without reasoning; 0 sets no bound. For a
    /// model that sometimes reasons until the output limit stops it, which
    /// at a local server's speed is minutes with nothing to show. termide's
    /// own loop only; a session takes a change from its next call.
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub reasoning_budget: u64,
    /// The model that reviews the calls of this one's sessions in `auto`
    /// mode, over `[ai.auto_reviewer]`: a connection and a model of it, or a
    /// connection's bare name. Unset leaves it to `[ai.auto_reviewer]`.
    #[serde(
        skip_serializing_if = "SideModel::is_unset",
        serialize_with = "SideModel::serialize_compact"
    )]
    pub reviewer: SideModel,
    /// Whether to identify termide to the endpoint, so its usage is filed
    /// under termide there rather than as unattributed. On by default, and
    /// offered only for the endpoints that keep such a breakdown
    /// ([`Connection::attribution`]); left on for one that stops taking them,
    /// it sends nothing.
    #[serde(skip_serializing_if = "agent_defaults::is_app_attribution")]
    pub app_attribution: bool,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

fn is_zero_u64(n: &u64) -> bool {
    *n == 0
}

/// A reasoning level, or the on/off switch it replaced.
fn reasoning_level<'de, D>(deserializer: D) -> Result<termide_agent_core::ThinkingLevel, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use termide_agent_core::ThinkingLevel;
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum LevelOrSwitch {
        Switch(bool),
        Level(ThinkingLevel),
    }
    Ok(match LevelOrSwitch::deserialize(deserializer)? {
        LevelOrSwitch::Switch(true) => ThinkingLevel::High,
        LevelOrSwitch::Switch(false) => ThinkingLevel::Off,
        LevelOrSwitch::Level(level) => level,
    })
}

/// A connection's provider name as written, trimmed and lowercased:
/// `Claude_Code` is `claude_code` everywhere it is compared.
fn provider_name<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(String::deserialize(deserializer)?
        .trim()
        .to_ascii_lowercase())
}

impl Default for Connection {
    fn default() -> Self {
        Self {
            provider: "openai_compatible".to_string(),
            base_url: agent_defaults::base_url(),
            model: String::new(),
            reasoning: String::new(),
            api_key_env: String::new(),
            context_window_fallback: None,
            context_window_limit: None,
            subagents: SideModel::default(),
            max_concurrent_requests: 0,
            reasoning_budget: 0,
            reviewer: SideModel::default(),
            // On: termide names itself to an endpoint that files usage by
            // app, since it already sends its name in `User-Agent` to every
            // endpoint.
            app_attribution: true,
        }
    }
}

/// The endpoints that keep a breakdown of usage by the app that sent it,
/// and what each expects an app to identify itself with. A fact about the
/// service, not a guess from its address: any other server — llama.cpp,
/// vLLM, Ollama, a self-hosted gateway — ignores these headers, so termide
/// offers the switch only for the hosts listed here.
///
/// The referer is the app's identifier at the service, so every user sending
/// it is filed under one shared app, whose usage these services show in
/// public.
pub const ATTRIBUTION_HOSTS: &[(&str, termide_agent_core::Attribution)] = &[
    (
        "openrouter.ai",
        termide_agent_core::Attribution {
            referer: "https://github.com/termide/termide",
            title: "Termide",
            categories: "cli-agent,programming-app",
        },
    ),
    (
        "api.trustedrouter.com",
        termide_agent_core::Attribution {
            referer: "https://github.com/termide/termide",
            title: "Termide",
            categories: "",
        },
    ),
    (
        "api.martllm.com",
        termide_agent_core::Attribution {
            referer: "https://github.com/termide/termide",
            title: "Termide",
            categories: "cli-agent,programming-app",
        },
    ),
];

/// The attribution `url`'s host takes: a listed host, or one under it.
#[must_use]
pub fn attribution_of(url: &str) -> Option<termide_agent_core::Attribution> {
    let host = url_host(url);
    ATTRIBUTION_HOSTS
        .iter()
        .find(|(known, _)| host == *known || host.ends_with(&format!(".{known}")))
        .map(|(_, attribution)| *attribution)
}

/// The lowercased host of `url`, without its port or an IPv6 address's
/// brackets.
#[must_use]
pub fn url_host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split('/').next().unwrap_or("");
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => authority.split(':').next().unwrap_or(""),
    };
    host.to_ascii_lowercase()
}

impl Connection {
    /// The context window to start with, until the provider reports one.
    #[must_use]
    pub fn effective_context_window(&self) -> u64 {
        self.context_window_fallback
            .unwrap_or(DEFAULT_CONTEXT_WINDOW_FALLBACK)
    }

    /// The reasoning budget a model spec takes: `None` for no bound.
    #[must_use]
    pub fn reasoning_budget(&self) -> Option<u64> {
        (self.reasoning_budget > 0).then_some(self.reasoning_budget)
    }

    /// Whether it drives a CLI agent over ACP rather than an endpoint.
    #[must_use]
    pub fn is_cli(&self) -> bool {
        is_cli_provider(&self.provider)
    }

    /// Whether the agents a session delegates to can run on it: termide's
    /// own loop on a model connection, or a copy of Claude Code on termide's
    /// tools. Codex and Gemini CLI keep tools of their own, so termide does
    /// not run its subagents on them.
    #[must_use]
    pub fn runs_subagents(&self) -> bool {
        !self.is_cli() || self.provider == "claude_code"
    }

    /// Whether its context window can be limited: a CLI agent with a
    /// setting for it, see [`Connection::context_window_limit`].
    #[must_use]
    pub fn takes_context_limit(&self) -> bool {
        matches!(self.provider.as_str(), "claude_code" | "codex")
    }

    /// The headers that identify termide to this connection's endpoint, when
    /// it files usage by the app that sent it ([`ATTRIBUTION_HOSTS`]) and
    /// [`Connection::app_attribution`] is on, as it is by default. Neither
    /// alone is enough: the switch on an endpoint that has no such notion,
    /// and the headers of a listed endpoint the switch is off for, both send
    /// nothing — so an endpoint changed under a left-on switch leaks nothing.
    #[must_use]
    pub fn attribution(&self) -> Option<termide_agent_core::Attribution> {
        self.app_attribution
            .then(|| attribution_of(&self.base_url))?
    }

    /// The smallest context window limit the agent takes, if any.
    #[must_use]
    pub fn min_context_limit(&self) -> Option<u64> {
        (self.provider == "claude_code").then_some(CLAUDE_CODE_MIN_CONTEXT_LIMIT)
    }

    /// The environment variable `api_key_env` names, when it is set and
    /// reads as a variable name rather than a pasted key.
    #[must_use]
    pub fn api_key_env_name(&self) -> Option<&str> {
        let name = self.api_key_env.trim();
        (!name.is_empty() && !self.api_key_env_looks_like_key()).then_some(name)
    }

    /// Whether `api_key_env` holds what looks like the key itself rather
    /// than the name of the variable holding it: a character a variable
    /// name does not have, a leading digit, a key's well-known prefix, or a
    /// long run of mixed-case letters and digits.
    #[must_use]
    pub fn api_key_env_looks_like_key(&self) -> bool {
        /// Prefixes of the keys of common services that would pass for a
        /// variable name otherwise.
        const KEY_PREFIXES: [&str; 5] = ["gsk_", "hf_", "AIza", "ghp_", "github_pat_"];
        let value = self.api_key_env.trim();
        if value.is_empty() {
            return false;
        }
        let name_chars = value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        let leading_digit = value.starts_with(|c: char| c.is_ascii_digit());
        let has = |test: fn(&char) -> bool| value.chars().any(|c| test(&c));
        let random = value.len() >= 32
            && has(char::is_ascii_lowercase)
            && has(char::is_ascii_uppercase)
            && has(char::is_ascii_digit);
        !name_chars
            || leading_digit
            || random
            || KEY_PREFIXES.iter().any(|prefix| value.starts_with(prefix))
    }
}

/// Claude Code reads a smaller `CLAUDE_CODE_AUTO_COMPACT_WINDOW` as this.
pub const CLAUDE_CODE_MIN_CONTEXT_LIMIT: u64 = 100_000;

/// `[ai] fold_blocks`: when reasoning and tool calls fold to one line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FoldBlocks {
    /// Folded from the start, while they still run.
    #[default]
    Immediately,
    /// In full while they run, folded once they finish.
    OnFinish,
    /// Never folded.
    Never,
}

impl FoldBlocks {
    /// Every choice, in the order the settings modal offers them.
    pub const ALL: [FoldBlocks; 3] = [
        FoldBlocks::Immediately,
        FoldBlocks::OnFinish,
        FoldBlocks::Never,
    ];

    /// The spelling configuration uses.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            FoldBlocks::Immediately => "immediately",
            FoldBlocks::OnFinish => "on-finish",
            FoldBlocks::Never => "never",
        }
    }
}

/// A model for side work — the `auto` reviewer, subagents, the `/goal`
/// judge, the `/handoff` brief: a connection, a model or a CLI agent's
/// subscription, and the model of it to use. An empty connection means the
/// session's; an empty model, the connection's own.
///
/// Written as a table; a bare string reads as a connection's name, the form
/// a connection's `reviewer` and `subagents` took before they could name a
/// model, and the one they are still written in when they name none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SideModel {
    pub connection: String,
    pub model: String,
}

impl SideModel {
    /// Neither a connection nor a model: whoever is asked falls back.
    #[must_use]
    pub fn is_unset(&self) -> bool {
        self.connection.trim().is_empty() && self.model.trim().is_empty()
    }

    /// The same, trimmed.
    #[must_use]
    pub fn trimmed(&self) -> Self {
        Self {
            connection: self.connection.trim().to_string(),
            model: self.model.trim().to_string(),
        }
    }

    /// A connection's bare name when no model is named, else the table.
    fn serialize_compact<S: serde::Serializer>(
        side: &Self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        if side.model.is_empty() {
            serializer.serialize_str(&side.connection)
        } else {
            side.serialize(serializer)
        }
    }
}

impl From<&str> for SideModel {
    fn from(connection: &str) -> Self {
        Self {
            connection: connection.to_string(),
            model: String::new(),
        }
    }
}

impl<'de> Deserialize<'de> for SideModel {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Table {
            #[serde(default)]
            connection: String,
            #[serde(default)]
            model: String,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum NameOrTable {
            Name(String),
            Table(Table),
        }
        Ok(match NameOrTable::deserialize(deserializer)? {
            NameOrTable::Name(connection) => Self::from(connection.as_str()),
            NameOrTable::Table(Table { connection, model }) => Self { connection, model },
        })
    }
}

/// Where an agent runs: `[ai.agents.<name>]` in the settings, or the
/// `connection`, `model` and `reasoning` of its `AGENT.md`. Each part is
/// optional: an empty connection leaves it to the next layer of the route,
/// a model without a connection is one of the connection the task lands on,
/// and an empty model is that connection's own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentRoute {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub connection: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model: String,
    /// `off` through `max` for termide's own loop, a CLI agent's own name of
    /// a level for one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reasoning: String,
}

impl AgentRoute {
    /// Nothing named: the route is left to the next layer.
    #[must_use]
    pub fn is_unset(&self) -> bool {
        self.connection.trim().is_empty()
            && self.model.trim().is_empty()
            && self.reasoning.trim().is_empty()
    }

    /// The same, trimmed.
    #[must_use]
    pub fn trimmed(&self) -> Self {
        Self {
            connection: self.connection.trim().to_string(),
            model: self.model.trim().to_string(),
            reasoning: self.reasoning.trim().to_string(),
        }
    }
}

impl AgentRoute {
    /// This route over `below`, the route resolved without it: each part
    /// it names wins, and a model or a reasoning level below goes with the
    /// connection it was resolved for, so a connection named here without a
    /// model runs its own.
    #[must_use]
    pub fn over(&self, below: &AgentRoute) -> AgentRoute {
        let top = self.trimmed();
        let moved = !top.connection.is_empty() && top.connection != below.connection;
        let part = |mine: &String, theirs: &String| {
            if !mine.is_empty() {
                mine.clone()
            } else if moved {
                String::new()
            } else {
                theirs.clone()
            }
        };
        AgentRoute {
            connection: if top.connection.is_empty() {
                below.connection.clone()
            } else {
                top.connection.clone()
            },
            model: part(&top.model, &below.model),
            reasoning: part(&top.reasoning, &below.reasoning),
        }
    }
}

impl From<&SideModel> for AgentRoute {
    fn from(side: &SideModel) -> Self {
        Self {
            connection: side.connection.clone(),
            model: side.model.clone(),
            reasoning: String::new(),
        }
    }
}

/// One layer of an agent's route, trimmed, and where it comes from.
struct RouteLayer {
    source: String,
    route: AgentRoute,
    /// The connection a model or level named without one belongs to; `None`
    /// for whatever connection the route lands on.
    bound: Option<String>,
}

/// `layers` merged, first to last: the connection is the first one named,
/// else `fallback`; the model and the reasoning level are the first named
/// by a layer whose parts belong to that connection — it names it, or names
/// none and is bound to none or to it. Also the source of the layer that
/// named the connection, if one did.
fn resolve_layers<'a>(layers: &'a [RouteLayer], fallback: &str) -> (AgentRoute, Option<&'a str>) {
    let named = layers
        .iter()
        .find(|layer| !layer.route.connection.is_empty());
    let connection = named.map_or(fallback, |layer| layer.route.connection.as_str());
    let fits = |layer: &RouteLayer| {
        if layer.route.connection.is_empty() {
            layer
                .bound
                .as_deref()
                .is_none_or(|bound| bound == connection)
        } else {
            layer.route.connection == connection
        }
    };
    let first = |part: fn(&AgentRoute) -> &String| {
        layers
            .iter()
            .filter(|layer| fits(layer))
            .map(|layer| part(&layer.route))
            .find(|value| !value.is_empty())
            .cloned()
            .unwrap_or_default()
    };
    let route = AgentRoute {
        connection: connection.to_string(),
        model: first(|route| &route.model),
        reasoning: first(|route| &route.reasoning),
    };
    (route, named.map(|layer| layer.source.as_str()))
}

/// `[ai.recall]`: how long each source of a `recall` search may take, and whether it
/// answers from its results with one model call before handing them back,
/// and with which model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecallSettings {
    /// Seconds each source may search, 0 for no limit; the sources search
    /// side by side, and what one found by its limit is returned, with a
    /// note that it stopped.
    pub sessions_timeout_secs: u64,
    pub git_timeout_secs: u64,
    pub files_timeout_secs: u64,
    /// Answer from the results instead of returning them as found.
    pub solver: bool,
    /// The connection whose model answers. Empty answers with the model the
    /// session runs on.
    pub connection: String,
    /// The model of that connection to answer with; empty takes the
    /// connection's own.
    pub model: String,
}

impl Default for RecallSettings {
    fn default() -> Self {
        Self {
            sessions_timeout_secs: 60,
            git_timeout_secs: 60,
            files_timeout_secs: 60,
            solver: false,
            connection: String::new(),
            model: String::new(),
        }
    }
}

/// `[ai.web]`: how the agent's web tools reach the web.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebSettings {
    /// `auto` (Chrome when found, else plain HTTP), `chrome` or `http`.
    /// Plain HTTP reads pages and searches through the engine's results
    /// page, which works only with an engine that does not build its results
    /// with JavaScript (DuckDuckGo, the default).
    pub backend: String,
    /// Search engine: the name of a file under `ai/web/engines/`.
    pub engine: String,
    /// Browser executable; empty looks for Chrome, Chromium, Edge or Brave in
    /// the usual places.
    pub chrome_path: String,
    /// How the browser shows itself: `headless` (no window; a captcha brings
    /// one up for the user), `minimized` (a real window kept out of the way)
    /// or `visible` (a window on screen, to watch what the agent opens).
    pub display: String,
}

impl Default for WebSettings {
    fn default() -> Self {
        Self {
            backend: "auto".to_string(),
            engine: "duckduckgo".to_string(),
            chrome_path: String::new(),
            display: "headless".to_string(),
        }
    }
}

/// Values `[ai.web] backend` accepts.
pub const WEB_BACKENDS: [&str; 3] = ["auto", "chrome", "http"];
/// Values `[ai.web] display` accepts.
pub const WEB_DISPLAYS: [&str; 3] = ["headless", "minimized", "visible"];

/// The search engines termide ships; the user may add more as files.
#[must_use]
pub fn builtin_web_engines() -> Vec<&'static str> {
    termide_agent_core::SEED_ENGINES
        .iter()
        .map(|(name, _)| *name)
        .collect()
}

impl AiSettings {
    /// The name of the connection new sessions start on: `connection` when it
    /// exists, else the first by name; `None` with no connections at all.
    #[must_use]
    pub fn default_connection(&self) -> Option<&str> {
        if self.connections.contains_key(&self.connection) {
            return Some(self.connection.as_str());
        }
        self.connections.keys().next().map(String::as_str)
    }

    /// The model that reviews `auto` mode calls of a session on connection
    /// `session`: what its `reviewer` names, else `[ai.auto_reviewer]`.
    #[must_use]
    pub fn reviewer_of(&self, session: &str) -> SideModel {
        self.side_of(
            session,
            |connection| &connection.reviewer,
            &self.auto_reviewer,
        )
    }

    /// Where the agents a session on connection `session` delegates to run:
    /// what its `subagents` names, else `[ai.subagents]`.
    #[must_use]
    pub fn subagents_of(&self, session: &str) -> SideModel {
        self.side_of(session, |connection| &connection.subagents, &self.subagents)
    }

    /// Where a task delegated to `agent` from a session on connection
    /// `session` runs, `defined` being what the agent's `AGENT.md` says.
    ///
    /// The layers, first to last: `[ai.agents.<agent>]`, the `AGENT.md`, the
    /// session connection's `subagents`, `[ai.subagents]`. The connection is
    /// the first one named, else the session's; the model and the reasoning
    /// level are the first named by a layer that names that connection or
    /// none — a model of another connection would not be served there. A
    /// connection named that does not exist, or that cannot run subagents
    /// (Codex, Gemini CLI), is an error that says so: the task does not go
    /// quietly where it was not meant to.
    ///
    /// The subagents' keys name a model without a connection for the
    /// session's connection, as everywhere else they are read: such a model
    /// is taken only when the task runs there. With no layer naming a
    /// connection, a session on a connection that cannot run subagents is an
    /// error too.
    pub fn route_of(
        &self,
        agent: &str,
        defined: &AgentRoute,
        session: &str,
    ) -> Result<AgentRoute, String> {
        let mut layers = self.own_layers(agent, defined);
        let subagents = AgentRoute::from(&self.subagents_of(session)).trimmed();
        layers.push(RouteLayer {
            source: format!("the subagents of connection {session}"),
            bound: subagents.connection.is_empty().then(|| session.to_string()),
            route: subagents,
        });
        let (route, named) = resolve_layers(&layers, session);
        match named {
            Some(source) => self
                .check_subagent_connection(&route.connection)
                .map_err(|why| format!("{source} routes {agent} to {why}"))?,
            None => {
                if self
                    .connections
                    .get(session)
                    .is_some_and(|connection| !connection.runs_subagents())
                {
                    return Err(format!(
                        "the session's connection {session}, a CLI agent on tools of its own, \
                         which cannot run subagents; route {agent} to a model connection or a \
                         Claude Code one, or choose one under Subagents on its settings page"
                    ));
                }
            }
        }
        Ok(route)
    }

    /// Where a panel switched to `agent` runs: `[ai.agents.<agent>]` and
    /// its `AGENT.md`, merged as [`Self::route_of`] merges them, without the
    /// subagents' keys, which say where a session hands its tasks rather
    /// than where it runs itself. The connection is empty when neither names
    /// one: the panel stays where it is.
    #[must_use]
    pub fn own_route_of(&self, agent: &str, defined: &AgentRoute) -> AgentRoute {
        resolve_layers(&self.own_layers(agent, defined), "").0
    }

    /// The layers of `agent`'s route that are its own: the user's
    /// `[ai.agents.<agent>]`, then its `AGENT.md`.
    fn own_layers(&self, agent: &str, defined: &AgentRoute) -> Vec<RouteLayer> {
        let user = self.agents.get(agent).map(|route| RouteLayer {
            source: format!("[ai.agents.{agent}]"),
            route: route.trimmed(),
            bound: None,
        });
        user.into_iter()
            .chain(std::iter::once(RouteLayer {
                source: format!("{agent}'s AGENT.md"),
                route: defined.trimmed(),
                bound: None,
            }))
            .collect()
    }

    /// Whether a subagent can run on connection `name`; the error is the
    /// connection named and why not, to follow "routes <agent> to".
    pub fn check_subagent_connection(&self, name: &str) -> Result<(), String> {
        match self.connections.get(name) {
            None => Err(format!(
                "connection {name}, which is not configured; configured: {}",
                self.connections
                    .keys()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            Some(found) if !found.runs_subagents() => Err(format!(
                "connection {name}, a {} agent on tools of its own, which cannot run \
                 subagents; route it to a model connection or a Claude Code one",
                found.provider
            )),
            Some(_) => Ok(()),
        }
    }

    /// The connections a subagent can run on, by name: model connections
    /// and Claude Code ones.
    #[must_use]
    pub fn subagent_connections(&self) -> Vec<&str> {
        self.connections
            .iter()
            .filter(|(_, connection)| connection.runs_subagents())
            .map(|(name, _)| name.as_str())
            .collect()
    }

    /// The side model connection `session` names in `own`, else `fallback`;
    /// trimmed either way.
    fn side_of(
        &self,
        session: &str,
        own: impl Fn(&Connection) -> &SideModel,
        fallback: &SideModel,
    ) -> SideModel {
        match self.connections.get(session).map(own) {
            Some(side) if !side.is_unset() => side.trimmed(),
            _ => fallback.trimmed(),
        }
    }

    /// The per-turn output bound to request, `None` when the setting is zero
    /// or negative and the model decides the length itself.
    #[must_use]
    pub fn output_limit(&self) -> Option<u64> {
        u64::try_from(self.max_tokens_per_turn)
            .ok()
            .filter(|&n| n > 0)
    }

    /// The permission mode new sessions start in, as configuration spells it
    /// (`ask`, `plan`, `edit`, `configured`, `auto`, `all`).
    #[must_use]
    pub fn permission_mode(&self) -> &'static str {
        self.permissions.mode.label()
    }

    /// Set the permission mode new sessions start in from its spelling;
    /// an unknown one is ignored.
    pub fn set_permission_mode(&mut self, label: &str) {
        if let Some(mode) = termide_agent_core::Mode::ALL
            .into_iter()
            .find(|mode| mode.label() == label)
        {
            self.permissions.mode = mode;
        }
    }
}

/// Every permission mode's spelling, in the order the UI offers them.
#[must_use]
pub fn permission_modes() -> Vec<&'static str> {
    termide_agent_core::Mode::ALL
        .into_iter()
        .map(termide_agent_core::Mode::label)
        .collect()
}

/// Whether an AI provider value names a CLI agent driven over ACP (Claude
/// Code, Codex, Gemini CLI) rather than a wire protocol the built-in loop speaks. Such a
/// provider brings its own endpoint, model and auth, so the endpoint/model/key
/// settings do not apply to it.
#[must_use]
pub fn is_cli_provider(provider: &str) -> bool {
    matches!(provider, "claude_code" | "codex" | "gemini_cli")
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            connection: String::new(),
            connections: std::collections::BTreeMap::new(),
            // No bound: the model decides how long to answer.
            max_tokens_per_turn: 0,
            reasoning: termide_agent_core::ThinkingLevel::High,
            permissions: termide_agent_core::PermissionRules::default(),
            auto_reviewer: SideModel::default(),
            subagents: SideModel::default(),
            agents: std::collections::BTreeMap::new(),
            goal_judge: SideModel::default(),
            handoff: SideModel::default(),
            compaction: termide_agent_core::CompactionPolicy::default(),
            fold_blocks: FoldBlocks::default(),
            web: WebSettings::default(),
            recall: RecallSettings::default(),
            bell_on_attention: true,
            on_limit: termide_agent_core::LimitPolicy::default(),
            max_terminal_sessions: 10,
            max_agent_messages: 100,
        }
    }
}

/// Syntax-highlighting settings.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HighlightSettings {
    /// User-defined keyword highlighters for file types that have no
    /// tree-sitter grammar. Each entry maps a set of extensions to a comment
    /// style plus keyword/type word lists.
    pub custom_languages: Vec<CustomLanguage>,
}

/// A user-defined keyword-based language for syntax highlighting.
///
/// Example (`config.toml`):
/// ```toml
/// [[highlight.custom_languages]]
/// name = "Alatyr"
/// extensions = ["al"]
/// line_comment = "##"
/// keywords = ["pub", "struct", "enum", "match", "if", "else", "and", "or", "not"]
/// types = ["u8", "i64", "usize", "ptr"]
/// ```
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomLanguage {
    /// Display name (shown in the editor status bar).
    pub name: String,
    /// File extensions (without the leading dot) this language applies to.
    pub extensions: Vec<String>,
    /// Line-comment lead-in, e.g. `"##"`, `"//"`, `"#"`.
    pub line_comment: Option<String>,
    /// Block-comment delimiters `["open", "close"]`, matched within one line.
    pub block_comment: Option<(String, String)>,
    /// Words coloured as keywords.
    pub keywords: Vec<String>,
    /// Words coloured as types.
    pub types: Vec<String>,
}

/// General application settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralSettings {
    /// Selected theme name
    #[serde(deserialize_with = "theme_name")]
    pub theme: String,

    /// Interface language: a code of `termide_i18n::SUPPORTED_LANGUAGES`, or `auto`
    pub language: String,

    /// Threshold width for auto-stacking panels (below this, panels stack vertically)
    pub auto_stack_threshold: u16,

    /// Minimum panel width during resize operations
    pub min_panel_width: u16,

    /// Enable Vim mode globally (disabled by default)
    /// - In editor: NORMAL/INSERT/VISUAL modes, operators, motions
    /// - In list panels: j/k/g/G navigation
    pub vim_mode: bool,

    /// Play bell sound when a file operation completes (enabled by default)
    pub bell_on_operation_complete: bool,

    /// Icon mode for panel titles (auto, emoji, unicode)
    pub icon_mode: IconMode,

    /// System resource monitor update interval in ms
    pub resource_monitor_interval: u64,

    /// Ask the terminal to report **every** key as an escape code
    /// (Kitty `REPORT_ALL_KEYS_AS_ESCAPE_CODES`). Read at startup only.
    ///
    /// Honoured on macOS alone, where Option is a text-composition
    /// modifier: without the flag `Option+F` arrives as the composed
    /// glyph `ƒ` with no ALT bit and every `Alt+<letter>` default is
    /// unreachable. The cost is that dead-key and IME composition
    /// (`Option+E` `E` → `é`) no longer reaches termide, so users who
    /// need composed input can turn this off and rebind instead.
    pub report_all_keys: bool,

    /// Start every instance in a detachable host, so that closing the
    /// terminal leaves it running and `termide --attach` picks it back up
    /// without having to remember `--detached` at launch.
    ///
    /// Off by default: it changes what closing a terminal means. An instance
    /// that outlives its window keeps its LSP servers, watchers and shells
    /// alive, which is the point when working over SSH and a surprise
    /// otherwise. Ignored when termide is launched with file arguments —
    /// `git commit` and friends wait for the editor to exit, and a detach
    /// would tell them the edit finished when it had not.
    ///
    /// Unix only; there is no instance host on Windows.
    pub always_detachable: bool,

    /// Reopen the projects of the last run at launch, in the background,
    /// around the project started in — what `termide --restore` and the
    /// Projects menu item do, except that the launch stays in its own
    /// directory and agents' unfinished work waits until its project is
    /// entered. `--no-restore` skips it once. Not done for `$EDITOR`
    /// launches, which take no project.
    pub restore_projects: bool,

    /// Global keyboard shortcuts
    pub keybindings: GlobalKeybindings,
}

/// The menus a user may hide, by name, in their default order.
pub const HIDEABLE_MENUS: [&str; 4] = ["bookmarks", "commands", "windows", "ai"];

/// The menus a user may put in another order, by name, in their default
/// order: the hideable ones and Options, which is always shown, since the
/// settings where a hidden menu is brought back are in it.
pub const ORDERED_MENUS: [&str; 5] = ["bookmarks", "commands", "windows", "ai", "options"];

/// The menu always shown last: the open projects' buttons follow it, and
/// their strip changes width as projects open and close, which would shift
/// any title after it.
pub const LAST_MENU: &str = "projects";

/// The indicators on the right of the menu bar, by name, in their default
/// order. The further right, the longer one stays on a bar too narrow for
/// all of them.
pub const INDICATORS: [&str; 5] = ["net", "battery", "ram", "cpu", "clock"];

/// What the menu bar shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MenuSettings {
    /// The menus the bar shows, in its order, by name: `bookmarks`,
    /// `commands`, `windows`, `ai`, `options`. A menu left out is hidden.
    /// `options` is never hidden: left out, it goes last. `projects` is always
    /// shown, last, and may be listed or not; an unknown name is ignored.
    pub items: Vec<String>,
    /// The indicators the bar shows, in its order, by name: those of
    /// [`INDICATORS`]. One left out is hidden, and all may be; the leftmost
    /// is the first to go where they don't all fit. An unknown name is
    /// ignored.
    pub indicators: Vec<String>,
}

impl Default for MenuSettings {
    fn default() -> Self {
        Self {
            items: ORDERED_MENUS.iter().map(|name| name.to_string()).collect(),
            indicators: INDICATORS.iter().map(|name| name.to_string()).collect(),
        }
    }
}

impl MenuSettings {
    /// The menus of the bar, in its order: the ones `items` lists, each
    /// once, Options among them or after them, then Projects.
    pub fn bar(&self) -> Vec<&'static str> {
        let mut bar = listed(&self.items, &ORDERED_MENUS);
        if !bar.contains(&"options") {
            bar.push("options");
        }
        bar.push(LAST_MENU);
        bar
    }

    /// Whether the menu `name` is shown.
    pub fn shows(&self, name: &str) -> bool {
        self.bar().contains(&name)
    }

    /// Show or hide the hideable menu `name`: a menu shown again goes
    /// before the first shown one that comes after it by default.
    pub fn set_shown(&mut self, name: &str, shown: bool) {
        if !HIDEABLE_MENUS.contains(&name) {
            return;
        }
        let mut items = self.bar();
        items.retain(|m| ORDERED_MENUS.contains(m));
        set_listed(&mut items, &ORDERED_MENUS, name, shown);
        self.items = items.into_iter().map(str::to_string).collect();
    }

    /// The indicators of the bar, in its order: the ones `indicators` lists,
    /// each once.
    pub fn indicator_bar(&self) -> Vec<&'static str> {
        listed(&self.indicators, &INDICATORS)
    }

    /// Whether the indicator `name` is shown where it fits.
    pub fn shows_indicator(&self, name: &str) -> bool {
        self.indicator_bar().contains(&name)
    }

    /// Show or hide the indicator `name`, placed as a menu is when shown
    /// again.
    pub fn set_indicator_shown(&mut self, name: &str, shown: bool) {
        let mut items = self.indicator_bar();
        set_listed(&mut items, &INDICATORS, name, shown);
        self.indicators = items.into_iter().map(str::to_string).collect();
    }
}

/// The names of `known` that `items` lists, in its order, each once.
fn listed(items: &[String], known: &[&'static str]) -> Vec<&'static str> {
    let mut list: Vec<&'static str> = Vec::new();
    for item in items {
        let name = item.trim().to_ascii_lowercase();
        if let Some(&name) = known.iter().find(|&&k| k == name) {
            if !list.contains(&name) {
                list.push(name);
            }
        }
    }
    list
}

/// Put `name` of `known` into `items` or take it out: put in, it goes before
/// the first one there that comes after it in `known`.
fn set_listed(items: &mut Vec<&'static str>, known: &[&'static str], name: &str, shown: bool) {
    items.retain(|&item| item != name);
    let rank = |name: &str| known.iter().position(|&k| k == name);
    let Some(place) = rank(name).filter(|_| shown) else {
        return;
    };
    let at = items
        .iter()
        .position(|item| rank(item) > Some(place))
        .unwrap_or(items.len());
    items.insert(at, known[place]);
}

/// Editor settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorSettings {
    /// Tab size (number of spaces)
    pub tab_size: usize,

    /// Show git diff status colors on line numbers
    pub show_git_diff: bool,

    /// Enable word wrap in editor
    pub word_wrap: bool,

    /// DEPRECATED: Use general.vim_mode instead.
    /// Kept for backward compatibility - will be migrated to general.vim_mode on load.
    #[serde(skip_serializing)]
    pub vim_mode: bool,

    /// Auto-indent new lines (inherit indentation from current line)
    pub auto_indent: bool,

    /// Auto-close brackets and quotes
    pub auto_close_brackets: bool,

    /// File size threshold in MB for disabling smart features
    pub large_file_threshold_mb: u64,

    /// Show inline git blame annotations
    pub show_blame: bool,

    /// Editor keyboard shortcuts
    pub keybindings: EditorKeybindings,
}

/// File manager settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FileManagerSettings {
    /// Minimum width to display extended columns (size, time)
    pub extended_view_width: usize,

    /// Maximum file size in MB for content search (skip larger files)
    pub content_search_max_file_size_mb: u64,

    /// When `true`, the wide view computes and shows directory sizes in the
    /// Size column for local filesystems. Remote VFS is never walked.
    pub dir_size_in_wide_view: bool,

    /// Per-directory time budget in milliseconds for that walk. A walk that
    /// exceeds this budget is reported with a dash marker. `0` disables the
    /// feature entirely.
    pub dir_size_budget_ms: u64,

    /// File manager keyboard shortcuts
    pub keybindings: FileManagerKeybindings,
}

/// Git status panel settings.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GitStatusSettings {
    /// Git status panel keyboard shortcuts
    pub keybindings: GitStatusKeybindings,
}

/// Git diff panel settings.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GitDiffSettings {
    /// Git diff panel keyboard shortcuts
    pub keybindings: GitDiffKeybindings,
}

/// Git log panel settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GitLogSettings {
    /// Git log panel keyboard shortcuts
    pub keybindings: GitLogKeybindings,
    /// Draw the commit graph with box-drawing pseudographics (`● │ ├ ╮ ╯`)
    /// computed from commit parents. When `false`, fall back to git's native
    /// ASCII `--graph` output.
    pub unicode_graph: bool,
}

impl Default for GitLogSettings {
    fn default() -> Self {
        Self {
            keybindings: GitLogKeybindings::default(),
            unicode_graph: true,
        }
    }
}

/// Database viewer panel settings.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabaseSettings {
    /// Database viewer panel keyboard shortcuts
    pub keybindings: DatabaseKeybindings,
}

/// File viewer panels settings (binary hex viewer, markdown/HTML preview).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewerSettings {
    /// Viewer keyboard shortcuts
    pub keybindings: ViewerKeybindings,
}

/// Terminal panel settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalSettings {
    /// Default shell path (None = auto-detect)
    pub default_shell: Option<String>,
    /// Lines of output a terminal keeps above its screen; 0 keeps none.
    /// Terminals opened after a change take it.
    pub scrollback_lines: usize,
    /// Start bash, zsh and fish so that they mark their prompts and
    /// commands (OSC 133). Terminals opened after a change take it.
    pub shell_integration: bool,
    /// Terminal keyboard shortcuts
    pub keybindings: TerminalKeybindings,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            default_shell: None,
            scrollback_lines: 10_000,
            shell_integration: true,
            keybindings: TerminalKeybindings::default(),
        }
    }
}

/// Logging settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LoggingSettings {
    /// Log file path (optional)
    pub file_path: Option<String>,

    /// Minimum log level (trace, debug, info, warn, error)
    pub min_level: String,
}

/// VFS (Virtual File System) settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VfsSettings {
    /// Connection timeout in seconds (default: 60)
    pub connection_timeout_secs: u64,
}

impl Default for VfsSettings {
    fn default() -> Self {
        Self {
            connection_timeout_secs: 60,
        }
    }
}

/// Password vault settings (`[vault]`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VaultSettings {
    /// Minutes without use after which the unlocked vault locks itself;
    /// 0 keeps it unlocked until termide exits (default: 15).
    pub lock_after_mins: u64,
}

impl Default for VaultSettings {
    fn default() -> Self {
        Self {
            lock_after_mins: 15,
        }
    }
}

/// Debugger settings (`[debug]`): which program each debugger is and the
/// flags it always gets, the debugger a Rust file uses without a command,
/// and where the debugged program's input and output go.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DebugSettings {
    /// The debuggers tried, in order, for a Rust file that has no debug
    /// command; the first one installed is used.
    pub native: Vec<String>,

    /// Where a debug adapter runs the program when the launch does not say:
    /// `terminal` (a terminal panel, where it reads the keyboard) or
    /// `panel` (the debug panel's output).
    pub console: String,

    /// Per-debugger settings, keyed by the name `commands.toml` uses
    /// (`lldb-dap`, `dlv-dap`, `gdb`…).
    #[serde(
        skip_serializing_if = "std::collections::BTreeMap::is_empty",
        deserialize_with = "map_with_removals"
    )]
    pub debuggers: std::collections::BTreeMap<String, DebuggerSettings>,
}

/// How one debugger is started (`[debug.debuggers.<name>]`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DebuggerSettings {
    /// The program to run instead of the one found on `PATH`: a custom
    /// LLVM's `lldb-dap`, a `dlv` outside `PATH`, the Python debugpy needs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,

    /// The debugger's flags for every launch, in place of its default ones
    /// (for `dlv-dap` in Termux, `--only-same-user=false`). A launch's own
    /// `debugger_args` come after these. Unset keeps the default; `[]` drops
    /// it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
}

impl Default for DebugSettings {
    fn default() -> Self {
        Self {
            native: ["lldb-dap", "gdb-dap", "lldb"].map(String::from).to_vec(),
            console: "terminal".to_string(),
            debuggers: Default::default(),
        }
    }
}

impl DebugSettings {
    /// The settings of debugger `name`, empty when it has none.
    pub fn debugger(&self, name: &str) -> DebuggerSettings {
        self.debuggers.get(name).cloned().unwrap_or_default()
    }
}

/// LSP (Language Server Protocol) settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LspSettings {
    /// Enable LSP support
    pub enabled: bool,

    /// Auto-trigger completion on typing
    pub auto_completion: bool,

    /// Delay before triggering auto-completion (ms)
    pub completion_delay_ms: u64,

    /// Delay before showing hover documentation (ms)
    pub hover_delay_ms: u64,

    /// Per-language server configurations: the built-ins, with each user
    /// entry laid over the built-in of the same language or added beside them.
    /// A built-in left out is written as `<language> = false`, so that it
    /// stays removed when the config is read back.
    #[serde(
        deserialize_with = "lsp_servers",
        serialize_with = "serialize_lsp_servers"
    )]
    pub servers: std::collections::HashMap<String, LspServerSettings>,
}

/// Configuration for a specific LSP server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LspServerSettings {
    /// Command to start the server. Defaulted so a server entry that omits it
    /// deserializes to an (unusable, logged-at-spawn) empty command rather than
    /// failing the whole config document and discarding every other setting.
    #[serde(default)]
    pub command: String,

    /// Command arguments
    #[serde(default)]
    pub args: Vec<String>,

    /// File patterns to identify project root
    #[serde(default)]
    pub root_markers: Vec<String>,
}

/// A theme name as written, with the old stock `default` read as the
/// default theme it always fell back to, so the settings window finds it in
/// the theme list.
fn theme_name<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let name = String::deserialize(deserializer)?;
    Ok(if name == "default" {
        defaults::THEME_NAME.to_string()
    } else {
        name
    })
}

mod agent_defaults {
    pub fn base_url() -> String {
        "http://127.0.0.1:10000/v1".to_string()
    }
    pub fn is_base_url(value: &str) -> bool {
        value == base_url()
    }
    pub fn is_app_attribution(value: &bool) -> bool {
        *value
    }
}

fn default_lsp_servers() -> std::collections::HashMap<String, LspServerSettings> {
    let mut servers = std::collections::HashMap::new();

    // Rust - rust-analyzer
    servers.insert(
        "rust".to_string(),
        LspServerSettings {
            command: "rust-analyzer".to_string(),
            args: vec![],
            root_markers: vec!["Cargo.toml".to_string()],
        },
    );

    // Python - pylsp or pyright
    servers.insert(
        "python".to_string(),
        LspServerSettings {
            command: "pylsp".to_string(),
            args: vec![],
            root_markers: vec![
                "pyproject.toml".to_string(),
                "setup.py".to_string(),
                "requirements.txt".to_string(),
            ],
        },
    );

    // TypeScript/JavaScript - typescript-language-server. The JSX variants
    // are languages of their own to the server, so they get their own keys.
    for lang in ["typescript", "typescriptreact"] {
        servers.insert(
            lang.to_string(),
            LspServerSettings {
                command: "typescript-language-server".to_string(),
                args: vec!["--stdio".to_string()],
                root_markers: vec!["tsconfig.json".to_string(), "package.json".to_string()],
            },
        );
    }

    for lang in ["javascript", "javascriptreact"] {
        servers.insert(
            lang.to_string(),
            LspServerSettings {
                command: "typescript-language-server".to_string(),
                args: vec!["--stdio".to_string()],
                root_markers: vec!["package.json".to_string()],
            },
        );
    }

    // Go - gopls
    servers.insert(
        "go".to_string(),
        LspServerSettings {
            command: "gopls".to_string(),
            args: vec![],
            root_markers: vec!["go.mod".to_string()],
        },
    );

    // PHP - PHPantom
    servers.insert(
        "php".to_string(),
        LspServerSettings {
            command: "phpantom_lsp".to_string(),
            args: vec![],
            root_markers: vec!["composer.json".to_string()],
        },
    );

    // Terraform - terraform-ls
    for lang in ["terraform", "terraform-vars"] {
        servers.insert(
            lang.to_string(),
            LspServerSettings {
                command: "terraform-ls".to_string(),
                args: vec!["serve".to_string()],
                root_markers: vec![".terraform.lock.hcl".to_string(), ".terraform".to_string()],
            },
        );
    }

    // Dockerfile/Compose - docker-language-server
    for lang in ["dockerfile", "dockercompose"] {
        servers.insert(
            lang.to_string(),
            LspServerSettings {
                command: "docker-language-server".to_string(),
                args: vec!["start".to_string(), "--stdio".to_string()],
                root_markers: vec![
                    "compose.yaml".to_string(),
                    "compose.yml".to_string(),
                    "docker-compose.yaml".to_string(),
                    "docker-compose.yml".to_string(),
                ],
            },
        );
    }

    servers
}

/// `[lsp.servers]` as written, laid over [`default_lsp_servers`] the way the
/// layered loader overlays files: an entry for a built-in language changes
/// only the fields it sets, any other entry is added. Without this a single
/// entry would replace the whole built-in table whenever a config is parsed
/// directly (`--config`, saving the config file from the editor). An entry
/// written as `false` removes the server, built-in or not.
fn lsp_servers<'de, D>(
    deserializer: D,
) -> Result<std::collections::HashMap<String, LspServerSettings>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error;
    let mut servers = default_lsp_servers();
    for (lang, entry) in entries_with_removals::<D>(deserializer)? {
        let Some(entry) = entry else {
            servers.remove(&lang);
            continue;
        };
        let merged = match servers.remove(&lang) {
            Some(builtin) => {
                let mut value = toml::Value::try_from(builtin).map_err(D::Error::custom)?;
                crate::diff::merge_partial(&mut value, &entry);
                value
            }
            None => entry,
        };
        let server = merged
            .try_into()
            .map_err(|e: toml::de::Error| D::Error::custom(format!("{lang}: {}", e.message())))?;
        servers.insert(lang, server);
    }
    Ok(servers)
}

/// The servers, and `<language> = false` for each built-in among
/// [`default_lsp_servers`] that is not there: without it a removed built-in
/// would come back from the defaults when the config is read again.
fn serialize_lsp_servers<S>(
    servers: &std::collections::HashMap<String, LspServerSettings>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    #[derive(Serialize)]
    #[serde(untagged)]
    enum Entry<'a> {
        Server(&'a LspServerSettings),
        Removed(bool),
    }
    let mut entries: std::collections::BTreeMap<&str, Entry> = servers
        .iter()
        .map(|(lang, server)| (lang.as_str(), Entry::Server(server)))
        .collect();
    let builtins = default_lsp_servers();
    for lang in builtins.keys() {
        entries
            .entry(lang.as_str())
            .or_insert(Entry::Removed(false));
    }
    serializer.collect_map(entries)
}

/// A table of named entries in which `<name> = false` removes the entry
/// a lower layer defined: the project file removing a connection or a
/// debugger of the global one. What is left must parse as `T`.
fn map_with_removals<'de, D, T>(
    deserializer: D,
) -> Result<std::collections::BTreeMap<String, T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    use serde::de::Error;
    let mut map = std::collections::BTreeMap::new();
    for (name, entry) in entries_with_removals::<D>(deserializer)? {
        if let Some(entry) = entry {
            let value = entry.try_into().map_err(|e: toml::de::Error| {
                D::Error::custom(format!("{name}: {}", e.message()))
            })?;
            map.insert(name, value);
        }
    }
    Ok(map)
}

/// The entries of a table of named entries, `None` for one written as
/// `false` — the removal marker [`crate::Config::save_to`] writes.
fn entries_with_removals<'de, D>(
    deserializer: D,
) -> Result<Vec<(String, Option<toml::Value>)>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error;
    std::collections::BTreeMap::<String, toml::Value>::deserialize(deserializer)?
        .into_iter()
        .map(|(name, entry)| match entry {
            toml::Value::Boolean(false) => Ok((name, None)),
            toml::Value::Boolean(true) => Err(D::Error::custom(format!(
                "{name}: expected a table, or `false` to remove it"
            ))),
            entry => Ok((name, Some(entry))),
        })
        .collect()
}

/// Legacy flat config format for migration.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct LegacyConfig {
    #[serde(deserialize_with = "theme_name")]
    pub theme: String,
    pub tab_size: usize,
    pub language: String,
    pub log_file_path: Option<String>,
    pub resource_monitor_interval: u64,
    pub min_panel_width: u16,
    pub show_git_diff: bool,
    pub fm_extended_view_width: usize,
    pub word_wrap: bool,
    pub min_log_level: String,
    pub large_file_threshold_mb: u64,
}

impl Default for LegacyConfig {
    fn default() -> Self {
        Self {
            theme: defaults::THEME_NAME.to_string(),
            tab_size: defaults::TAB_SIZE,
            language: defaults::LANGUAGE.to_string(),
            log_file_path: None,
            resource_monitor_interval: defaults::RESOURCE_MONITOR_INTERVAL,
            min_panel_width: defaults::MIN_PANEL_WIDTH,
            show_git_diff: defaults::SHOW_GIT_DIFF,
            fm_extended_view_width: defaults::EXTENDED_VIEW_WIDTH,
            word_wrap: defaults::WORD_WRAP,
            min_log_level: defaults::MIN_LOG_LEVEL.to_string(),
            large_file_threshold_mb: defaults::LARGE_FILE_THRESHOLD_MB,
        }
    }
}

impl From<LegacyConfig> for Config {
    fn from(legacy: LegacyConfig) -> Self {
        Self {
            general: GeneralSettings {
                theme: legacy.theme,
                language: legacy.language,
                auto_stack_threshold: legacy.min_panel_width, // migrate old field
                resource_monitor_interval: legacy.resource_monitor_interval,
                ..GeneralSettings::default()
            },
            editor: EditorSettings {
                tab_size: legacy.tab_size,
                show_git_diff: legacy.show_git_diff,
                word_wrap: legacy.word_wrap,
                large_file_threshold_mb: legacy.large_file_threshold_mb,
                ..EditorSettings::default()
            },
            file_manager: FileManagerSettings {
                extended_view_width: legacy.fm_extended_view_width,
                ..FileManagerSettings::default()
            },
            logging: LoggingSettings {
                file_path: legacy.log_file_path,
                min_level: legacy.min_log_level,
            },
            ..Self::default()
        }
    }
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            theme: defaults::THEME_NAME.to_string(),
            language: defaults::LANGUAGE.to_string(),
            auto_stack_threshold: defaults::AUTO_STACK_THRESHOLD,
            min_panel_width: defaults::MIN_PANEL_WIDTH,
            vim_mode: defaults::VIM_MODE,
            bell_on_operation_complete: defaults::BELL_ON_OPERATION_COMPLETE,
            icon_mode: IconMode::default(),
            resource_monitor_interval: defaults::RESOURCE_MONITOR_INTERVAL,
            report_all_keys: true,
            always_detachable: false,
            restore_projects: true,
            keybindings: GlobalKeybindings::default(),
        }
    }
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            tab_size: defaults::TAB_SIZE,
            show_git_diff: defaults::SHOW_GIT_DIFF,
            word_wrap: defaults::WORD_WRAP,
            vim_mode: false, // deprecated, use general.vim_mode
            auto_indent: true,
            auto_close_brackets: true,
            large_file_threshold_mb: defaults::LARGE_FILE_THRESHOLD_MB,
            show_blame: true,
            keybindings: EditorKeybindings::default(),
        }
    }
}

impl Default for FileManagerSettings {
    fn default() -> Self {
        Self {
            extended_view_width: defaults::EXTENDED_VIEW_WIDTH,
            content_search_max_file_size_mb: defaults::CONTENT_SEARCH_MAX_FILE_SIZE_MB,
            dir_size_in_wide_view: defaults::FM_DIR_SIZE_IN_WIDE_VIEW,
            dir_size_budget_ms: defaults::FM_DIR_SIZE_BUDGET_MS,
            keybindings: FileManagerKeybindings::default(),
        }
    }
}

impl Default for LoggingSettings {
    fn default() -> Self {
        Self {
            file_path: None,
            min_level: defaults::MIN_LOG_LEVEL.to_string(),
        }
    }
}

impl Default for LspSettings {
    fn default() -> Self {
        Self {
            enabled: defaults::LSP_ENABLED,
            auto_completion: defaults::LSP_AUTO_COMPLETION,
            completion_delay_ms: defaults::LSP_COMPLETION_DELAY_MS,
            hover_delay_ms: defaults::LSP_HOVER_DELAY_MS,
            servers: default_lsp_servers(),
        }
    }
}

impl Config {
    /// Fill all None keybinding values with their defaults.
    ///
    /// This ensures that when serializing to TOML, all keybindings
    /// are written with their values (either user-configured or defaults).
    /// Also migrates deprecated settings (e.g., editor.vim_mode -> general.vim_mode)
    /// and brings values the settings window would refuse back within its
    /// bounds, as a file can hold anything.
    pub fn normalize(&mut self) {
        self.general.resource_monitor_interval = self
            .general
            .resource_monitor_interval
            .max(defaults::MIN_RESOURCE_MONITOR_INTERVAL);
        self.terminal.scrollback_lines = self
            .terminal
            .scrollback_lines
            .min(defaults::MAX_SCROLLBACK_LINES);

        // Migrate deprecated editor.vim_mode to general.vim_mode
        // If editor.vim_mode is true and general.vim_mode is false (default),
        // it means user has old config with [editor] vim_mode = true
        if self.editor.vim_mode && !self.general.vim_mode {
            self.general.vim_mode = true;
        }
        // Clear deprecated field after migration
        self.editor.vim_mode = false;

        self.general.keybindings.with_defaults();
        self.editor.keybindings.with_defaults();
        self.file_manager.keybindings.with_defaults();
        self.git_status.keybindings.with_defaults();
        self.git_diff.keybindings.with_defaults();
        self.git_log.keybindings.with_defaults();
        self.database.keybindings.with_defaults();
        self.viewer.keybindings.with_defaults();
        self.terminal.keybindings.with_defaults();
    }
}

#[cfg(test)]
mod terminal_settings_tests;

#[cfg(test)]
mod menu_settings_tests;

#[cfg(test)]
mod ai_settings_tests;

#[cfg(test)]
mod keybinding_default_tests;

#[cfg(test)]
mod lsp_default_tests;

#[cfg(test)]
mod serde_default_tests;
