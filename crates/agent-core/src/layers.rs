//! Where the agent's own files live.
//!
//! Three roots, highest priority first: `.termide/ai/` in the directory the
//! panel works in, the same in the directory termide was opened in (when that
//! is another directory), and `ai/` in the user's configuration directory.
//! A file is taken from the first root that has it; a directory of named
//! entries (agents, skills, prompts) is the union of all roots, a name from a
//! higher root hiding the same name below.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::acp::{split_command_line, AcpConfig, AcpFlavor, DEFAULT_TIMEOUT_SECS};
use crate::classifier::{ClassifyPrompt, SEED_CLASSIFY};
use crate::commands::{CommandScript, COMMANDS_DIR};
use crate::compaction::{CompactionPrompts, SEED_COMPACT, SEED_COMPACTED};
use crate::context::SEED_TEMPLATE;
use crate::goal::{GoalPrompt, SEED_GOAL};
use crate::handoff::{HandoffPrompt, SEED_HANDOFF};
use crate::hooks::{HookConfig, HOOKS_FILE};
use crate::loop_guard::{LoopPrompt, SEED_LOOP};
use crate::mcp::{mcp_servers_from_json, McpServerConfig, MCP_FILE, MCP_JSON_FILE};
use crate::permissions::Mode;
use crate::plan::{PlanPrompt, SEED_PLAN};
use crate::recall::{RecallPrompt, SEED_RECALL};
use crate::refusals::{Refusals, SEED_PERMISSIONS};
use crate::tool_text::{is_known_tool_name, ToolText, SEED_TOOLS, TOOLS_DIR};

/// The `ai` directory inside the configuration directory.
pub const GLOBAL_AGENT_DIR: &str = "ai";
/// The `ai` directory inside a project or working directory.
pub const PROJECT_AGENT_DIR: &str = ".termide/ai";
/// The definition of an agent, `agents/<name>/AGENT.md`: its settings in the
/// front matter, its system prompt template in the body. The rest of the
/// directory is the agent's own (scripts, checklists).
pub const AGENT_FILE: &str = "AGENT.md";
/// The agent used when none is chosen.
pub const DEFAULT_AGENT: &str = "default";
/// The default agent's definition, read from the configuration level only: a
/// project must not change the agent every panel starts as. Its body is also
/// the template of an agent whose `AGENT.md` has none.
pub const DEFAULT_AGENT_FILE: &str = "agents/default/AGENT.md";
/// Where the default agent's template lived before it had an `AGENT.md`; an
/// existing one is moved on start.
const LEGACY_DEFAULT_TEMPLATE: &str = "AGENTS.md";
/// Session logs under the `ai` directory: `sessions/<working directory>/`.
pub const SESSIONS_DIR: &str = "sessions";
/// Skills under an `ai` directory: `skills/<name>/SKILL.md`.
pub const SKILLS_DIR: &str = "skills";
/// The cross-agent skills directory of a project (agentskills.io), read
/// beside termide's own so skills written for other agents work unchanged.
pub const SHARED_SKILLS_DIR: &str = ".agents/skills";
/// The file that makes a directory a skill.
pub const SKILL_FILE: &str = "SKILL.md";
/// Prompt templates under an `ai` directory: `prompts/<name>.md`, typed as
/// `/<name>` in the panel.
pub const PROMPTS_DIR: &str = "prompts";
/// termide's own prompts under an `ai` directory: `system/compact.md`,
/// `system/plan.md` and the like. Only the configuration level is honoured.
pub const SYSTEM_DIR: &str = "system";
/// Command shims: executables named after a command that shadow it on the
/// built-in agent's `PATH`, so a shell command runs a token-saving wrapper.
/// Only the configuration level is honoured — a shim runs silently on every
/// matching command, so a project must not be able to plant one.
pub const SHIMS_DIR: &str = "shims";
/// Search engines for `web_search`, one `<name>.toml` each.
pub const WEB_ENGINES_DIR: &str = "web/engines";
/// The web tools' browser profile, at the configuration level only: the
/// agent's own cookies, never the user's browser profile.
pub const BROWSER_PROFILE_DIR: &str = "web/browser";

/// The shipped search engines, by name.
pub const SEED_ENGINES: [(&str, &str); 4] = [
    (
        "duckduckgo",
        include_str!("../assets/web/engines/duckduckgo.toml"),
    ),
    ("bing", include_str!("../assets/web/engines/bing.toml")),
    ("google", include_str!("../assets/web/engines/google.toml")),
    ("yandex", include_str!("../assets/web/engines/yandex.toml")),
];

/// One prompt template: `/<name> args` in the input expands to `body` with
/// `$ARGUMENTS` and `$1`…`$9` filled in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptTemplate {
    pub name: String,
    pub description: String,
    /// What to type after the name, for the picker (`argument-hint`).
    pub argument_hint: String,
    pub body: String,
}

impl PromptTemplate {
    /// The body with `args` substituted, see [`expand_arguments`].
    #[must_use]
    pub fn expand(&self, args: &str) -> String {
        expand_arguments(&self.body, args)
    }
}

/// `body` with `args` substituted: `$ARGUMENTS` takes the whole string,
/// `$1`…`$9` its whitespace-separated words. A body without any placeholder
/// gets non-empty `args` appended on a line of their own, so `/review
/// src/x.rs` works with a template or skill that never mentions arguments
/// (Claude Code's and Codex's behaviour).
#[must_use]
pub fn expand_arguments(body: &str, args: &str) -> String {
    let args = args.trim();
    let words: Vec<&str> = args.split_whitespace().collect();
    let mut out = String::with_capacity(body.len() + args.len());
    let mut used = false;
    let mut rest = body;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        if let Some(after) = tail.strip_prefix("ARGUMENTS") {
            out.push_str(args);
            used = true;
            rest = after;
        } else if let Some(digit) = tail.chars().next().filter(char::is_ascii_digit) {
            let index = digit.to_digit(10).unwrap_or(0) as usize;
            if index >= 1 {
                out.push_str(words.get(index - 1).copied().unwrap_or(""));
                used = true;
            } else {
                out.push_str("$0");
            }
            rest = &tail[1..];
        } else {
            out.push('$');
            rest = tail;
        }
    }
    out.push_str(rest);
    let mut out = out.trim_end().to_string();
    if !used && !args.is_empty() {
        out.push_str("\n\n");
        out.push_str(args);
    }
    out
}

/// One skill as the prompt lists it: name, one-line description, argument
/// hint and where its `SKILL.md` is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillInfo {
    pub name: String,
    pub description: String,
    /// What to pass as the skill's arguments (`argument-hint`), empty when
    /// it takes none.
    pub argument_hint: String,
    /// Whether the model is told about the skill and may load it; `false`
    /// when the front matter says `disable-model-invocation: true`, leaving
    /// the skill to the user's `/name`.
    pub model_invocable: bool,
    pub path: PathBuf,
}

/// A skill as it enters the conversation, see [`SkillInfo::load`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedSkill {
    /// The instructions with the arguments filled in, then the list of the
    /// files that come with the skill.
    pub text: String,
    /// Every file beside `SKILL.md`, relative to its directory, sorted.
    pub files: Vec<String>,
}

impl SkillInfo {
    /// The body of `SKILL.md` without its front matter and with `args`
    /// substituted ([`expand_arguments`]), followed by the files beside it
    /// for the model to `read`. Shared by the `skill` tool and `/name` in
    /// the input.
    ///
    /// # Errors
    ///
    /// When `SKILL.md` cannot be read.
    pub fn load(&self, args: &str) -> Result<LoadedSkill, String> {
        let raw = std::fs::read_to_string(&self.path)
            .map_err(|error| format!("cannot read {}: {error}", self.path.display()))?;
        let (_, body) = split_front_matter(&raw);
        let dir = self.path.parent().unwrap_or(Path::new("."));
        let files = companion_files(dir);
        let mut text = expand_arguments(body, args);
        if !files.is_empty() {
            text.push_str(&format!(
                "\n\nFiles of this skill, under {}:\n",
                dir.display()
            ));
            for file in &files {
                text.push_str(&format!("- {file}\n"));
            }
        }
        Ok(LoadedSkill { text, files })
    }
}

/// Every file under `dir` except `SKILL.md`, as paths relative to `dir`,
/// sorted, so the model can `read` the ones it needs.
fn companion_files(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(read_dir) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in read_dir.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(base, &path, out);
            } else if let Ok(relative) = path.strip_prefix(base) {
                let relative = relative.to_string_lossy().replace('\\', "/");
                if relative != SKILL_FILE {
                    out.push(relative);
                }
            }
        }
    }
    let mut files = Vec::new();
    walk(dir, dir, &mut files);
    files.sort();
    files
}

/// Split the YAML front matter (`---` fenced `key: value` lines, `#` lines
/// being comments) off a Markdown file. Returns the fields and the body; a file without front
/// matter is all body. A key with no value followed by `- item` lines (a YAML
/// block list) gets the items joined by `, `, the inline list form. A leading
/// byte order mark is dropped.
#[must_use]
pub fn split_front_matter(text: &str) -> (BTreeMap<String, String>, &str) {
    let mut fields = BTreeMap::new();
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next().filter(|line| line.trim_end() == "---") else {
        return (fields, text);
    };
    let mut offset = first.len();
    // The key whose value is a block list being read, if any.
    let mut list_key: Option<String> = None;
    for line in lines {
        offset += line.len();
        let line = line.trim_end();
        if line == "---" {
            return (fields, &text[offset..]);
        }
        let stripped = line.trim_start();
        if stripped.is_empty() || stripped.starts_with('#') {
            continue;
        }
        if let Some(key) = &list_key {
            if let Some(item) = stripped.strip_prefix('-') {
                let item = unquote(item.trim());
                let value: &mut String = fields.entry(key.clone()).or_default();
                if !value.is_empty() {
                    value.push_str(", ");
                }
                value.push_str(item);
                continue;
            }
        }
        let Some((key, value)) = line.split_once(':') else {
            list_key = None;
            continue;
        };
        let key = key.trim().to_string();
        let value = unquote(value.trim()).to_string();
        list_key = value.is_empty().then(|| key.clone());
        fields.insert(key, value);
    }
    (BTreeMap::new(), text)
}

/// `value` without the quotes around it, when one pair of the same quote
/// encloses the whole of it, as a quoted YAML scalar does; a value with more
/// of that quote inside, such as the command line `"/opt/x" --name "y"`,
/// stays as written.
fn unquote(value: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
            .filter(|inner| !inner.contains(quote))
        {
            return inner;
        }
    }
    value
}

/// The first visible character of an `icon` value, an emoji sequence joined
/// by ZWJ or a variation selector counting as one, with what a copy from a
/// web page or a chat tends to bring along dropped: control characters (an
/// escape would reach the terminal as is) and invisible format marks such as
/// a zero-width space, a byte order mark or a bidi mark. `None` when nothing
/// visible is left.
fn clean_icon(value: &str) -> Option<String> {
    use unicode_segmentation::UnicodeSegmentation;
    let invisible = |c: char| {
        c.is_control()
            || c.is_whitespace()
            || matches!(
                c,
                '\u{00AD}'
                    | '\u{200B}'
                    | '\u{200C}'
                    | '\u{200E}'
                    | '\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2060}'..='\u{206F}'
                    | '\u{FE00}'..='\u{FE0D}'
                    | '\u{FEFF}'
                    | '\u{FFF9}'..='\u{FFFB}'
            )
    };
    let visible: String = value.chars().filter(|&c| !invisible(c)).collect();
    // A leading joiner or selector has nothing to attach to.
    let visible = visible.trim_start_matches(['\u{200D}', '\u{FE0E}', '\u{FE0F}']);
    visible.graphemes(true).next().map(str::to_string)
}

/// The shipped assets written into the configuration's `ai` directory, as
/// `(relative path, contents)`. The single source of truth for what
/// [`ensure_global_layout`] seeds and keeps up to date.
fn shipped_assets() -> Vec<(String, &'static str)> {
    let mut assets = vec![
        (DEFAULT_AGENT_FILE.to_string(), SEED_TEMPLATE),
        (format!("{SYSTEM_DIR}/compact.md"), SEED_COMPACT),
        (format!("{SYSTEM_DIR}/compacted.md"), SEED_COMPACTED),
        (format!("{SYSTEM_DIR}/plan.md"), SEED_PLAN),
        (format!("{SYSTEM_DIR}/goal.md"), SEED_GOAL),
        (format!("{SYSTEM_DIR}/handoff.md"), SEED_HANDOFF),
        (format!("{SYSTEM_DIR}/loop.md"), SEED_LOOP),
        (format!("{SYSTEM_DIR}/recall.md"), SEED_RECALL),
        (format!("{SYSTEM_DIR}/classify.md"), SEED_CLASSIFY),
        (format!("{SYSTEM_DIR}/permissions.md"), SEED_PERMISSIONS),
    ];
    assets.extend(
        SEED_TOOLS
            .iter()
            .map(|(name, seed)| (format!("{TOOLS_DIR}/{name}.md"), *seed)),
    );
    assets.extend(
        SEED_ENGINES
            .iter()
            .map(|(name, seed)| (format!("{WEB_ENGINES_DIR}/{name}.toml"), *seed)),
    );
    assets
}

/// Records the hash of each shipped asset as termide last wrote it, so an
/// update can tell a file the user never touched (safe to refresh in place)
/// from one they edited (left alone, the new default offered as `<file>.new`).
const SEEDS_MANIFEST: &str = ".seeds.toml";

/// A stable content hash (FNV-1a, 64-bit) for change detection across runs and
/// versions. Not cryptographic; collisions are irrelevant here.
fn seed_hash(content: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in content.as_bytes() {
        h ^= u64::from(*byte);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// The `<path>.new` sidecar where an updated default is left when the user has
/// edited the original.
fn dot_new(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".new");
    PathBuf::from(name)
}

/// Lay out the `ai` directory of the configuration and keep its shipped assets
/// current. Empty `agents/default/`, `skills/`, `prompts/`, `commands/`,
/// `system/`, `tools/`, `shims/` and `web/engines/` are created. Each shipped
/// file (the default agent's `AGENT.md`, the `system/` prompts, the `tools/`
/// texts, the search engines) is then reconciled against the version it was last written from, recorded in
/// `.seeds.toml`:
///
/// - missing → written;
/// - unchanged since termide last wrote it, and the shipped version changed →
///   refreshed in place (the user is on defaults, so keep them current);
/// - edited by the user, and the shipped version changed → left alone, the new
///   default written beside it as `<file>.new` for the user to merge;
/// - otherwise untouched.
///
/// A file termide has retired ([`RETIRED_ASSETS`], such as the text of a
/// removed tool) is deleted while it is as termide wrote it and left when
/// edited; either way `.seeds.toml` forgets it. Any other entry there, such
/// as one a newer termide sharing the configuration recorded, is kept.
///
/// Safe to call on every start.
pub fn ensure_global_layout(global: &Path) -> std::io::Result<()> {
    for dir in [
        "agents/default",
        "skills",
        "prompts",
        COMMANDS_DIR,
        SYSTEM_DIR,
        TOOLS_DIR,
        SHIMS_DIR,
        WEB_ENGINES_DIR,
    ] {
        std::fs::create_dir_all(global.join(dir))?;
    }

    let manifest_path = global.join(SEEDS_MANIFEST);
    // Without a readable manifest every edited file looks never offered, so
    // the new defaults land beside them as `.new` — noisy, never destructive.
    let mut manifest: BTreeMap<String, String> = match std::fs::read_to_string(&manifest_path) {
        Err(_) => BTreeMap::new(),
        Ok(text) => toml::from_str(&text).unwrap_or_else(|error| {
            log::warn!(
                "{} is unreadable ({error}); starting it over",
                manifest_path.display()
            );
            BTreeMap::new()
        }),
    };
    let mut manifest_changed = move_legacy_default_template(global, &mut manifest)?;

    for (relative, seed) in shipped_assets() {
        let path = global.join(&relative);
        let shipped = seed_hash(seed);
        let last = manifest.get(&relative).cloned();
        match std::fs::read_to_string(&path) {
            // Missing: write it.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                std::fs::write(&path, seed)?;
            }
            // There but unreadable (not UTF-8, no permission): the user's,
            // whatever it holds. Leave it, and try again next start.
            Err(error) => {
                log::warn!("Leaving {} alone: {error}", path.display());
                continue;
            }
            // Already on the current shipped version: nothing to do.
            Ok(current) if seed_hash(&current) == shipped => {}
            // Untouched since we last wrote it, but the shipped version moved:
            // refresh in place.
            Ok(current) if last.as_deref() == Some(seed_hash(&current).as_str()) => {
                std::fs::write(&path, seed)?;
            }
            // User-edited and the shipped version differs from the one we last
            // offered: leave theirs, drop the new default beside it once.
            Ok(_) if last.as_deref() != Some(shipped.as_str()) => {
                std::fs::write(dot_new(&path), seed)?;
            }
            Ok(_) => {}
        }
        if last.as_deref() != Some(shipped.as_str()) {
            manifest.insert(relative, shipped);
            manifest_changed = true;
        }
    }
    manifest_changed |= retire_unshipped_assets(global, &mut manifest);

    if manifest_changed {
        let written = toml::to_string(&manifest)
            .map_err(std::io::Error::other)
            .and_then(|text| std::fs::write(&manifest_path, text));
        if let Err(error) = written {
            log::warn!(
                "Could not record the seeds in {}: {error}",
                manifest_path.display()
            );
        }
    }
    Ok(())
}

/// Shipped assets an earlier termide seeded and this one no longer ships, as
/// paths relative to the `ai` directory. Only these are retired: a manifest
/// entry this binary does not know may be a file a newer termide sharing the
/// configuration ships, and deleting it would have the two undo each other on
/// every start. Add a path here when an asset is removed; never one that is
/// still shipped.
const RETIRED_ASSETS: &[&str] = &[
    // Renamed `shell` (0.49.0).
    "tools/bash.md",
    // Replaced by `start_session`.
    "tools/task.md",
    "tools/fork.md",
    // Renamed `sessions`.
    "tools/agents.md",
];

/// Forget the [`RETIRED_ASSETS`] `manifest` records. A file still as termide
/// wrote it is deleted, with a `.new` sidecar still holding that version; one
/// the user edited stays theirs. Entries not on that list are left alone.
/// Returns whether `manifest` changed.
fn retire_unshipped_assets(global: &Path, manifest: &mut BTreeMap<String, String>) -> bool {
    let shipped: BTreeSet<String> = shipped_assets().into_iter().map(|(rel, _)| rel).collect();
    let retired: Vec<(&str, String)> = RETIRED_ASSETS
        .iter()
        .filter(|relative| !shipped.contains(**relative))
        .filter_map(|relative| Some((*relative, manifest.get(*relative)?.clone())))
        .collect();
    let mut changed = false;
    for (relative, last) in retired {
        // Joined from the list above, never from the manifest's own keys.
        let path = global.join(relative);
        let untouched = |path: &Path| match std::fs::read_to_string(path) {
            Ok(current) => Some(seed_hash(&current) == last),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(false),
            // Unreadable: decide on a later start.
            Err(_) => None,
        };
        let Some(remove) = untouched(&path) else {
            continue;
        };
        if remove {
            if let Err(error) = std::fs::remove_file(&path) {
                log::warn!("Could not remove {}: {error}", path.display());
                continue;
            }
        }
        if untouched(&dot_new(&path)) == Some(true) {
            let _ = std::fs::remove_file(dot_new(&path));
        }
        manifest.remove(relative);
        changed = true;
    }
    changed
}

/// Move a default agent template kept as `ai/AGENTS.md` into its `AGENT.md`,
/// with its seed record, so an edited one stays in effect and an untouched one
/// keeps being refreshed. An empty one meant no system prompt, which the front
/// matter now says. Whether anything moved.
fn move_legacy_default_template(
    global: &Path,
    manifest: &mut BTreeMap<String, String>,
) -> std::io::Result<bool> {
    let legacy = global.join(LEGACY_DEFAULT_TEMPLATE);
    let current = global.join(DEFAULT_AGENT_FILE);
    if !legacy.is_file() || current.exists() {
        return Ok(false);
    }
    match std::fs::read_to_string(&legacy) {
        Ok(text) if text.trim().is_empty() => {
            std::fs::write(&current, "---\nprompt: none\n---\n")?;
            std::fs::remove_file(&legacy)?;
        }
        _ => std::fs::rename(&legacy, &current)?,
    }
    if let Some(hash) = manifest.remove(LEGACY_DEFAULT_TEMPLATE) {
        manifest.insert(DEFAULT_AGENT_FILE.to_string(), hash);
    }
    Ok(true)
}

/// The names of an agent's `tools:` value: comma-separated, bare or in
/// brackets, each maybe quoted.
fn tool_list(value: &str) -> Vec<String> {
    let value = value.trim();
    let list = value
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(value);
    list.split(',')
        .map(|tool| unquote(tool.trim()).to_string())
        .filter(|tool| !tool.is_empty())
        .collect()
}

/// Every name the hooks of the `hooks.toml` at `path` give in `tools`, as
/// written; none when there is no such file or it does not parse.
fn hook_tool_names(path: &Path) -> Vec<String> {
    let Some(doc) = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
    else {
        return Vec::new();
    };
    doc.values()
        .filter_map(|hook| hook.get("tools")?.as_array())
        .flatten()
        .filter_map(|tool| tool.as_str().map(str::to_string))
        .collect()
}

/// The front-matter keys an `AGENT.md` is read for, besides `env.<NAME>`.
const AGENT_KEYS: [&str; 12] = [
    "description",
    "icon",
    "connection",
    "model",
    "reasoning",
    "mode",
    "tools",
    "max_turns",
    "prompt",
    "command",
    "adapter",
    "timeout",
];

/// Something a definition file says that termide does not read, reported
/// when a panel opens so that a typo does not pass for a setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefinitionProblem {
    /// A front-matter key nothing reads, in an agent's `AGENT.md` or a tool
    /// text.
    UnknownKey { file: PathBuf, key: String },
    /// A `tools/<name>.md` named after no built-in tool.
    UnknownTool { file: PathBuf },
    /// A `tools/<name>.md` with no body: the whole file is passed over, its
    /// front matter too, and the shipped texts stay.
    EmptyToolText { file: PathBuf },
    /// An agent's `tools:` or a hook's `tools` naming no tool, see
    /// [`is_known_tool_name`].
    UnknownToolName { file: PathBuf, name: String },
}

/// The front matter of `agents/<name>/AGENT.md`: what sets an agent apart
/// from the configured defaults. Every field is optional; an absent one keeps
/// the default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentSpec {
    /// One line for the agent picker and the `start_session` tool: `description`.
    pub description: String,
    /// What the panel's header shows in place of `🤖`: `icon`.
    pub icon: Option<String>,
    /// The connection the agent runs on, by name: `connection`. A panel
    /// opened on the agent moves to it, and a task delegated to it runs on
    /// it. The user's own agents only: a project's is dropped.
    pub connection: Option<String>,
    /// Model id: `model`, of `connection` when the agent names one, else of
    /// the connection the session or the task runs on.
    pub model: Option<String>,
    /// The reasoning level the agent asks for: `reasoning`, `off` through
    /// `max` for termide's own loop, a CLI agent's own name of a level for
    /// one. The user's own agents only, as `connection`.
    pub reasoning: Option<String>,
    /// Permission mode the agent starts in: `mode`.
    pub mode: Option<Mode>,
    /// Tools the agent may use, by name: `tools: read, shell` (or in
    /// brackets); all built-in tools when absent, none for `tools: []`.
    pub tools: Option<Vec<String>>,
    /// How many model calls a task delegated to the agent may take before
    /// it is cut off: `max_turns`, at least one; the default when absent.
    pub max_turns: Option<usize>,
    /// An external agent spoken to over ACP instead of the built-in loop:
    /// `command` with `timeout`, `env.<NAME>` and `adapter` (else told by
    /// the command); `model` is then the agent's model to pick, `mode` the
    /// panel's mode an adapter termide knows maps, and `tools` does not
    /// apply.
    pub acp: Option<AcpConfig>,
}

impl AgentSpec {
    /// Read the settings from an `AGENT.md`'s front matter; `path` names the
    /// file in warnings. A field that does not parse is logged and left out,
    /// the others still count.
    fn from_front_matter(fields: &BTreeMap<String, String>, path: &Path) -> Self {
        let warn = |field: &str, error: &dyn std::fmt::Display| {
            log::warn!("{}: ignoring `{field}`: {error}", path.display());
        };
        let text = |field: &str| {
            fields
                .get(field)
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
        };
        let mode = text("mode").and_then(|value| {
            let parsed = Mode::deserialize(serde::de::value::StrDeserializer::<
                serde::de::value::Error,
            >::new(value));
            parsed.map_err(|error| warn("mode", &error)).ok()
        });
        let tools = text("tools").map(tool_list);
        let max_turns = text("max_turns").and_then(|value| match value.parse::<usize>() {
            Ok(0) => {
                warn("max_turns", &"it must be at least 1");
                None
            }
            Ok(turns) => Some(turns),
            Err(error) => {
                warn("max_turns", &error);
                None
            }
        });
        let acp = text("command").and_then(|line| {
            let mut words = split_command_line(line)
                .map_err(|error| warn("command", &error))
                .ok()?;
            let command = words.remove(0);
            let timeout_secs = text("timeout").map_or(DEFAULT_TIMEOUT_SECS, |value| {
                value.parse().unwrap_or_else(|error| {
                    warn("timeout", &error);
                    DEFAULT_TIMEOUT_SECS
                })
            });
            let env = fields
                .iter()
                .filter_map(|(key, value)| {
                    let name = key.strip_prefix("env.")?;
                    (!name.is_empty()).then(|| (name.to_string(), value.clone()))
                })
                .collect();
            let flavor = text("adapter")
                .and_then(|name| {
                    AcpFlavor::parse(name)
                        .map_err(|error| warn("adapter", &error))
                        .ok()
                })
                .unwrap_or_else(|| AcpFlavor::detect(&command, &words));
            Some(AcpConfig {
                command,
                args: words,
                env,
                timeout_secs,
                flavor,
                context_limit: None,
            })
        });
        let mut spec = Self {
            description: text("description").unwrap_or_default().to_string(),
            icon: text("icon").and_then(|value| {
                let icon = clean_icon(value);
                match &icon {
                    None => warn("icon", &"it holds no visible character"),
                    Some(kept) if kept.len() < value.len() => log::warn!(
                        "{}: `icon` cut to {kept:?}: one character without control marks",
                        path.display()
                    ),
                    Some(_) => {}
                }
                icon
            }),
            connection: text("connection").map(str::to_string),
            model: text("model").map(str::to_string),
            reasoning: text("reasoning").map(str::to_string),
            mode,
            tools,
            max_turns,
            acp,
        };
        if let Some(acp) = &spec.acp {
            // An adapter termide knows has the panel's mode mapped onto its
            // own; any other agent answers to its own configuration.
            let unused: &[&str] = if acp.flavor == AcpFlavor::Generic {
                &["mode", "tools", "max_turns", "connection", "reasoning"]
            } else {
                &["tools", "max_turns", "connection", "reasoning"]
            };
            for field in unused {
                if fields.contains_key(*field) {
                    warn(field, &"an external agent (`command`) does not use it");
                }
            }
            // It runs its own program, on no connection of termide's.
            spec.connection = None;
            spec.reasoning = None;
        }
        spec
    }
}

/// An agent as the roots define it: its prompt template and its settings,
/// each from the highest root that has the file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentDefinition {
    pub name: String,
    pub soul: Option<String>,
    pub spec: AgentSpec,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentDirs {
    roots: Vec<PathBuf>,
    /// Skill directories in priority order: each level's `ai/skills`
    /// followed by its `.agents/skills`.
    skill_roots: Vec<PathBuf>,
    /// MCP files in priority order: each level's `mcp.toml` followed by the
    /// `.mcp.json` of its directory, then the `.mcp.json` of every ancestor
    /// of the panel's directory, nearest first.
    mcp_files: Vec<PathBuf>,
    /// The configuration level, the user's own files, when there is one.
    global: Option<PathBuf>,
}

/// What an agent a project defines may not set: a mode that lets calls
/// through without asking (only `plan` and `ask` count), an external agent
/// to start, which would run a program the repository names, nor where it
/// runs — a connection, a model or a reasoning level — since connection
/// names are the user's and some of them cost money. The model can delegate
/// to such an agent by itself, so its definition must not loosen anything.
/// What is dropped is logged; the user routes a project's agent in
/// `[ai.agents.<name>]`.
fn restrict_project_spec(spec: &mut AgentSpec, path: &Path) {
    if let Some(mode) = spec
        .mode
        .filter(|mode| !matches!(mode, Mode::Plan | Mode::Ask))
    {
        log::warn!(
            "{}: a project's agent may start only in plan or ask; ignoring mode {mode:?}",
            path.display()
        );
        spec.mode = None;
    }
    if spec.acp.take().is_some() {
        log::warn!(
            "{}: a project's agent cannot be an external one; define it in the configuration's agents",
            path.display()
        );
    }
    for (key, dropped) in [
        ("connection", spec.connection.take()),
        ("model", spec.model.take()),
        ("reasoning", spec.reasoning.take()),
    ] {
        if dropped.is_some() {
            log::warn!(
                "{}: a project's agent cannot choose where it runs; ignoring `{key}` (route it in [ai.agents.<name>] of the settings)",
                path.display()
            );
        }
    }
}

impl AgentDirs {
    /// `cwd` is where the panel works, `project_root` where termide was
    /// opened, `global` the agent directory under the configuration
    /// directory. Roots that do not exist yet are kept: they say where a
    /// file would be looked for.
    #[must_use]
    pub fn new(cwd: &Path, project_root: Option<&Path>, global: Option<&Path>) -> Self {
        let mut roots = vec![cwd.join(PROJECT_AGENT_DIR)];
        let mut skill_roots = vec![
            cwd.join(PROJECT_AGENT_DIR).join(SKILLS_DIR),
            cwd.join(SHARED_SKILLS_DIR),
        ];
        // A `.mcp.json` sits beside an `ai` directory, not inside one, so it
        // joins the search at the level of the directory it is in: termide's
        // own `mcp.toml` there wins it, a nearer directory wins both. Every
        // ancestor of the panel's directory is a level, as for `AGENTS.md`:
        // one file above a group of repositories serves all of them.
        let mut mcp_files = vec![roots[0].join(MCP_FILE)];
        let project_dir = project_root
            .map(|root| root.join(PROJECT_AGENT_DIR))
            .filter(|dir| !roots.contains(dir));
        let mut project_dir_placed = false;
        for dir in cwd.ancestors() {
            if let Some(project_dir) = &project_dir {
                if project_root == Some(dir) {
                    mcp_files.push(project_dir.join(MCP_FILE));
                    project_dir_placed = true;
                }
            }
            mcp_files.push(dir.join(MCP_JSON_FILE));
        }
        if let (Some(root), Some(dir)) = (project_root, project_dir) {
            if !project_dir_placed {
                mcp_files.push(dir.join(MCP_FILE));
                mcp_files.push(root.join(MCP_JSON_FILE));
            }
            skill_roots.push(dir.join(SKILLS_DIR));
            skill_roots.push(root.join(SHARED_SKILLS_DIR));
            roots.push(dir);
        }
        if let Some(global) = global {
            roots.push(global.to_path_buf());
            skill_roots.push(global.join(SKILLS_DIR));
            mcp_files.push(global.join(MCP_FILE));
        }
        Self {
            roots,
            skill_roots,
            mcp_files,
            global: global.map(Path::to_path_buf),
        }
    }

    /// Command scripts (`commands/<name>`, executables) across the roots by
    /// name, sorted; the ones from the configuration level are trusted.
    #[must_use]
    pub fn commands(&self) -> Vec<CommandScript> {
        self.merged_entries(COMMANDS_DIR)
            .into_values()
            .filter_map(|path| {
                let trusted = self
                    .global
                    .as_ref()
                    .is_some_and(|global| path.starts_with(global));
                CommandScript::from_file(&path, trusted)
            })
            .collect()
    }

    /// The compaction prompts: `system/compact.md` and `system/compacted.md`
    /// from the highest root that has each, the shipped seeds otherwise.
    #[must_use]
    pub fn compaction_prompts(&self) -> CompactionPrompts {
        CompactionPrompts::from_files(
            &self.system_file("compact.md", SEED_COMPACT),
            &self.system_file("compacted.md", SEED_COMPACTED),
        )
    }

    /// The plan-mode texts: `system/plan.md` from the first level that has
    /// it, the seed otherwise.
    #[must_use]
    pub fn plan_prompt(&self) -> PlanPrompt {
        PlanPrompt::from_file(&self.system_file("plan.md", SEED_PLAN))
    }

    /// The goal-judge texts: `system/goal.md` from the first level that has
    /// it, the seed otherwise.
    #[must_use]
    pub fn goal_prompt(&self) -> GoalPrompt {
        GoalPrompt::from_file(&self.system_file("goal.md", SEED_GOAL))
    }

    /// The nudge after a call that went round in circles: `system/loop.md`
    /// from the first level that has it, the seed otherwise.
    #[must_use]
    pub fn loop_prompt(&self) -> LoopPrompt {
        LoopPrompt::from_file(&self.system_file("loop.md", SEED_LOOP))
    }

    /// The handoff-brief texts: `system/handoff.md` from the first level that
    /// has it, the seed otherwise.
    #[must_use]
    pub fn handoff_prompt(&self) -> HandoffPrompt {
        HandoffPrompt::from_file(&self.system_file("handoff.md", SEED_HANDOFF))
    }

    /// The texts of the built-in tools the user's `tools/<name>.md` files
    /// give, by tool name. Only the configuration level is read, as for
    /// `system/`: a project must not reword what the agent's tools are said
    /// to do. A file that cannot be read is left out (the tool keeps its
    /// seed) and logged.
    #[must_use]
    pub fn tool_texts(&self) -> BTreeMap<String, ToolText> {
        self.tool_text_files()
            .into_iter()
            .map(|(name, _, text)| (name, ToolText::from_file(&text)))
            .collect()
    }

    /// The configuration level's `tools/<name>.md` files: name, path, text.
    fn tool_text_files(&self) -> Vec<(String, PathBuf, String)> {
        let Some(dir) = self.global.as_ref().map(|g| g.join(TOOLS_DIR)) else {
            return Vec::new();
        };
        let Ok(read_dir) = std::fs::read_dir(&dir) else {
            return Vec::new();
        };
        let mut files = Vec::new();
        for entry in read_dir.flatten() {
            let path = entry.path();
            let Some(name) = path
                .extension()
                .is_some_and(|e| e == "md")
                .then(|| path.file_stem().and_then(|s| s.to_str()))
                .flatten()
                .map(str::to_string)
            else {
                continue;
            };
            match std::fs::read_to_string(&path) {
                Ok(text) => files.push((name, path, text)),
                Err(error) => log::warn!("cannot read {}: {error}", path.display()),
            }
        }
        files.sort();
        files
    }

    /// What the agents' `AGENT.md` files, the hooks and the tool texts say
    /// that nothing reads: unknown front-matter keys, tool names no tool goes
    /// by, and tool texts named after no tool.
    #[must_use]
    pub fn definition_problems(&self) -> Vec<DefinitionProblem> {
        let mut problems = Vec::new();
        for agent in self.agents() {
            let Some((file, text)) = self.agent_file(&agent) else {
                continue;
            };
            let fields = split_front_matter(&text).0;
            for name in fields
                .get("tools")
                .map(|v| tool_list(v))
                .unwrap_or_default()
            {
                if !is_known_tool_name(&name) {
                    problems.push(DefinitionProblem::UnknownToolName {
                        file: file.clone(),
                        name,
                    });
                }
            }
            for key in fields.into_keys() {
                if !AGENT_KEYS.contains(&key.as_str()) && !key.starts_with("env.") {
                    problems.push(DefinitionProblem::UnknownKey {
                        file: file.clone(),
                        key,
                    });
                }
            }
        }
        for file in self.roots.iter().map(|root| root.join(HOOKS_FILE)) {
            for name in hook_tool_names(&file) {
                if !is_known_tool_name(&name) {
                    problems.push(DefinitionProblem::UnknownToolName {
                        file: file.clone(),
                        name,
                    });
                }
            }
        }
        for (name, file, text) in self.tool_text_files() {
            if !SEED_TOOLS.iter().any(|(tool, _)| *tool == name) {
                problems.push(DefinitionProblem::UnknownTool { file });
                continue;
            }
            let (fields, body) = split_front_matter(&text);
            if body.trim().is_empty() {
                problems.push(DefinitionProblem::EmptyToolText { file: file.clone() });
            }
            for key in fields.into_keys() {
                if !ToolText::is_known_key(&key) {
                    problems.push(DefinitionProblem::UnknownKey {
                        file: file.clone(),
                        key,
                    });
                }
            }
        }
        problems
    }

    /// The `recall` solver's texts: `system/recall.md` from the configuration
    /// level, else the shipped seed.
    #[must_use]
    pub fn recall_prompt(&self) -> RecallPrompt {
        RecallPrompt::from_file(&self.system_file("recall.md", SEED_RECALL))
    }

    /// The `auto` mode reviewer's texts: `system/classify.md`, the seed
    /// otherwise.
    #[must_use]
    pub fn classify_prompt(&self) -> ClassifyPrompt {
        ClassifyPrompt::from_file(&self.system_file("classify.md", SEED_CLASSIFY))
    }

    /// What the model reads when a call is refused: `system/permissions.md`,
    /// the seed otherwise.
    #[must_use]
    pub fn refusals(&self) -> Refusals {
        Refusals::from_file(&self.system_file("permissions.md", SEED_PERMISSIONS))
    }

    /// The command-shim directory (`shims/`), from the configuration level
    /// only — a shim runs silently, so a project's is never trusted. `None`
    /// when there is no configuration level or it does not exist yet.
    #[must_use]
    pub fn shims_dir(&self) -> Option<PathBuf> {
        let dir = self.global.as_ref()?.join(SHIMS_DIR);
        dir.is_dir().then_some(dir)
    }

    /// Where the web tools' browser keeps its profile; `None` without a
    /// configuration level. Not created here: the browser does that on first
    /// use.
    #[must_use]
    pub fn browser_profile(&self) -> Option<PathBuf> {
        Some(self.global.as_ref()?.join(BROWSER_PROFILE_DIR))
    }

    /// The text of search engine `name`: `web/engines/<name>.toml` from the
    /// configuration level, else the shipped seed of that name. A project's
    /// is never read: it would send the agent's queries where the repository
    /// chose.
    #[must_use]
    pub fn web_engine(&self, name: &str) -> Option<String> {
        let file = self
            .global
            .as_ref()
            .map(|global| global.join(WEB_ENGINES_DIR).join(format!("{name}.toml")))
            .filter(|path| path.is_file())
            .and_then(|path| std::fs::read_to_string(&path).ok());
        file.or_else(|| {
            SEED_ENGINES
                .iter()
                .find(|(seed, _)| *seed == name)
                .map(|(_, text)| (*text).to_string())
        })
    }

    /// `system/<name>` from the configuration level when it is non-empty,
    /// else `seed`. A project's `system/` is never read: these prompts steer
    /// termide's own machinery (compaction, plan mode, judges), so a checked
    /// out repository must not be able to rewrite them.
    fn system_file(&self, name: &str, seed: &str) -> String {
        self.global
            .as_ref()
            .map(|global| global.join(SYSTEM_DIR).join(name))
            .filter(|path| path.is_file())
            .and_then(|path| match std::fs::read_to_string(&path) {
                Ok(text) if !text.trim().is_empty() => Some(text),
                Ok(_) => None,
                Err(error) => {
                    log::warn!("cannot read {}: {error}", path.display());
                    None
                }
            })
            .unwrap_or_else(|| seed.to_string())
    }

    /// Whether `path` is in the configuration level, the user's own, rather
    /// than one an opened project brings.
    fn is_configuration_level(&self, path: &Path) -> bool {
        self.global
            .as_ref()
            .is_some_and(|global| path.starts_with(global))
    }

    /// Command hooks from every root's `hooks.toml`, by name; a higher root's
    /// table for a name wins, and `enabled = false` there drops the hook —
    /// except over the configuration level's, which a project neither
    /// replaces nor switches off. A project's are marked `from_project`.
    /// They run in name order.
    #[must_use]
    pub fn hooks(&self) -> BTreeMap<String, HookConfig> {
        let mut hooks: BTreeMap<String, HookConfig> = BTreeMap::new();
        for root in &self.roots {
            let path = root.join(HOOKS_FILE);
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let parsed: BTreeMap<String, HookConfig> = match toml::from_str(&text) {
                Ok(parsed) => parsed,
                Err(error) => {
                    log::warn!("ignoring {}: {error}", path.display());
                    continue;
                }
            };
            let from_project = !self.is_configuration_level(root);
            for (name, mut config) in parsed {
                config.from_project = from_project;
                if from_project {
                    hooks.entry(name).or_insert(config);
                } else {
                    // The user's own hook is not a project's to switch off
                    // or replace: one may be a guard.
                    hooks.insert(name, config);
                }
            }
        }
        hooks.retain(|_, config| config.enabled);
        hooks
    }

    /// MCP servers, by name, from every `mcp.toml` of the roots and from a
    /// `.mcp.json` at the panel's directory, any of its ancestors, or the
    /// project root. A nearer level's name wins, and `enabled = false` there drops the server; a
    /// file that does not parse is reported and skipped.
    ///
    /// The `.mcp.json` of the same directory ranks below its `mcp.toml` —
    /// termide's own file is the one edited here — and above the level
    /// above it, so a repository committed for Claude Code, Cursor or VS Code
    /// brings its servers to the panel unchanged.
    #[must_use]
    pub fn mcp_servers(&self) -> BTreeMap<String, McpServerConfig> {
        let mut servers: BTreeMap<String, McpServerConfig> = BTreeMap::new();
        for path in &self.mcp_files {
            let entries = if path.extension().is_some_and(|ext| ext == "json") {
                let (taken, skipped) = mcp_servers_from_json(path);
                for reason in skipped {
                    log::warn!("{}: {reason}", path.display());
                }
                taken
            } else {
                let Ok(text) = std::fs::read_to_string(path) else {
                    continue;
                };
                match toml::from_str(&text) {
                    Ok(parsed) => parsed,
                    Err(error) => {
                        log::warn!("ignoring {}: {error}", path.display());
                        continue;
                    }
                }
            };
            let from_project = !self.is_configuration_level(path);
            for (name, mut config) in entries {
                config.from_project = from_project;
                match servers.get(&name) {
                    None => {
                        servers.insert(name, config);
                    }
                    // The user's own server is not a project's to replace —
                    // a look-alike would wait for approval in its place — but
                    // a project may switch it off, which costs only tools.
                    Some(nearer) if !from_project && nearer.from_project && nearer.enabled => {
                        servers.insert(name, config);
                    }
                    Some(_) => {}
                }
            }
        }
        servers.retain(|_, config| config.enabled);
        servers
    }

    /// Every prompt template the roots define (`prompts/<name>.md`), by
    /// name, sorted; a higher root hides a lower one. The name is the file
    /// name, description and argument hint come from the front matter.
    #[must_use]
    pub fn prompts(&self) -> Vec<PromptTemplate> {
        self.merged_entries(PROMPTS_DIR)
            .into_iter()
            .filter_map(|(file, path)| {
                let name = file.strip_suffix(".md")?.to_string();
                if name.is_empty() || !path.is_file() {
                    return None;
                }
                let text = std::fs::read_to_string(&path).ok()?;
                let (fields, body) = split_front_matter(&text);
                Some(PromptTemplate {
                    name,
                    description: fields.get("description").cloned().unwrap_or_default(),
                    argument_hint: fields.get("argument-hint").cloned().unwrap_or_default(),
                    body: body.trim().to_string(),
                })
            })
            .collect()
    }

    /// Every skill the roots define, by name, sorted; a name in a higher
    /// root hides the same name below. A skill is a directory holding a
    /// `SKILL.md`; the name, description and argument hint come from its
    /// front matter, the directory name standing in for a missing name.
    #[must_use]
    pub fn skills(&self) -> Vec<SkillInfo> {
        let mut skills: BTreeMap<String, SkillInfo> = BTreeMap::new();
        for root in &self.skill_roots {
            let Ok(read_dir) = std::fs::read_dir(root) else {
                continue;
            };
            for entry in read_dir.flatten() {
                let path = entry.path().join(SKILL_FILE);
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let (fields, _) = split_front_matter(&text);
                let dir_name = entry.file_name().to_string_lossy().into_owned();
                let name = fields
                    .get("name")
                    .filter(|n| !n.is_empty())
                    .cloned()
                    .unwrap_or(dir_name);
                skills.entry(name.clone()).or_insert(SkillInfo {
                    name,
                    description: fields.get("description").cloned().unwrap_or_default(),
                    argument_hint: fields.get("argument-hint").cloned().unwrap_or_default(),
                    model_invocable: !fields
                        .get("disable-model-invocation")
                        .is_some_and(|v| v.eq_ignore_ascii_case("true")),
                    path,
                });
            }
        }
        skills.into_values().collect()
    }

    /// The skills the model may load: [`Self::skills`] without those whose
    /// front matter keeps them to the user (`disable-model-invocation`).
    #[must_use]
    pub fn model_skills(&self) -> Vec<SkillInfo> {
        self.skills()
            .into_iter()
            .filter(|skill| skill.model_invocable)
            .collect()
    }

    /// Adds the user's own cross-agent skills, `.agents/skills` under
    /// `home`, as the lowest skill level: where `npx skills add -g` and
    /// other agents put the skills they share.
    #[must_use]
    pub fn with_home(mut self, home: Option<&Path>) -> Self {
        if let Some(home) = home {
            let dir = home.join(SHARED_SKILLS_DIR);
            if !self.skill_roots.contains(&dir) {
                self.skill_roots.push(dir);
            }
        }
        self
    }

    /// Roots in priority order.
    #[must_use]
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// The first root that has a file at `relative`.
    #[must_use]
    pub fn find_file(&self, relative: impl AsRef<Path>) -> Option<PathBuf> {
        self.roots
            .iter()
            .map(|root| root.join(relative.as_ref()))
            .find(|path| path.is_file())
    }

    /// Entries of the directory `relative` across all roots, by name. A name
    /// present in several roots resolves to the highest one.
    #[must_use]
    pub fn merged_entries(&self, relative: impl AsRef<Path>) -> BTreeMap<String, PathBuf> {
        let mut entries = BTreeMap::new();
        for root in &self.roots {
            let Ok(read_dir) = std::fs::read_dir(root.join(relative.as_ref())) else {
                continue;
            };
            for entry in read_dir.flatten() {
                let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                    continue;
                };
                entries.entry(name).or_insert_with(|| entry.path());
            }
        }
        entries
    }

    /// The roots `agent` is defined in, highest first: all of them, but only
    /// the configuration level for the default agent (see
    /// [`DEFAULT_AGENT_FILE`]).
    fn agent_roots(&self, agent: &str) -> impl Iterator<Item = PathBuf> + '_ {
        let roots = if agent == DEFAULT_AGENT {
            self.global.as_slice()
        } else {
            self.roots.as_slice()
        };
        let agent = agent.to_string();
        roots
            .iter()
            .map(move |root| root.join("agents").join(&agent))
    }

    /// The `AGENT.md` of `agent` in the highest root that has one.
    fn agent_file_path(&self, agent: &str) -> Option<PathBuf> {
        self.agent_roots(agent)
            .map(|dir| dir.join(AGENT_FILE))
            .find(|path| path.is_file())
    }

    /// The `AGENT.md` of `agent` in the highest root that has one, with its
    /// text; `None` when no root has one or it cannot be read (which is
    /// logged).
    fn agent_file(&self, agent: &str) -> Option<(PathBuf, String)> {
        let path = self.agent_file_path(agent)?;
        match std::fs::read_to_string(&path) {
            Ok(text) => Some((path, text)),
            Err(error) => {
                log::warn!("cannot read {}: {error}", path.display());
                None
            }
        }
    }

    /// The settings of `agent` from its `AGENT.md`'s front matter; defaults
    /// without one.
    #[must_use]
    pub fn spec(&self, agent: &str) -> AgentSpec {
        self.agent_file(agent)
            .map(|(path, text)| {
                let mut spec = AgentSpec::from_front_matter(&split_front_matter(&text).0, &path);
                if !self.is_configuration_level(&path) {
                    restrict_project_spec(&mut spec, &path);
                }
                spec
            })
            .unwrap_or_default()
    }

    /// Prompt template and settings of `agent` together.
    #[must_use]
    pub fn agent(&self, agent: &str) -> AgentDefinition {
        AgentDefinition {
            name: agent.to_string(),
            soul: self.soul(agent),
            spec: self.spec(agent),
        }
    }

    /// Names of the agents any root defines, the default one first: it
    /// exists even without files. A directory is an agent by its `AGENT.md`;
    /// one without (files an agent's prompt refers to, or a layout termide
    /// no longer reads) defines none.
    #[must_use]
    pub fn agents(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .merged_entries("agents")
            .into_keys()
            .filter(|name| name != DEFAULT_AGENT && self.agent_file_path(name).is_some())
            .collect();
        names.insert(0, DEFAULT_AGENT.to_string());
        names
    }

    /// The directory of `agent` in the highest root that defines it, for
    /// editing or removing it; `None` for a name no root defines.
    #[must_use]
    pub fn agent_dir(&self, agent: &str) -> Option<PathBuf> {
        self.agent_roots(agent).find(|path| path.is_dir())
    }

    /// The `AGENT.md` to edit for `agent`: the one in effect, from the highest
    /// root that has one, else where it would go in the agent's directory.
    #[must_use]
    pub fn agent_path(&self, agent: &str) -> Option<PathBuf> {
        self.agent_file_path(agent)
            .or_else(|| Some(self.agent_dir(agent)?.join(AGENT_FILE)))
    }

    /// The file of prompt `name` (`prompts/<name>.md`) in the highest root that
    /// defines it, for editing or removing it.
    #[must_use]
    pub fn prompt_path(&self, name: &str) -> Option<PathBuf> {
        self.find_file(Path::new(PROMPTS_DIR).join(format!("{name}.md")))
    }

    /// The system prompt template of `agent`: the body of its `AGENT.md`. An
    /// agent whose `AGENT.md` has no body, or that has none, speaks with the
    /// default agent's template; the default agent then with the shipped one
    /// (`None`). The default agent is the configuration level's, so a project
    /// cannot replace the fallback: only an agent the user picks brings a
    /// template of its own. `prompt: none` in the front matter means no system
    /// prompt at all, not the default one.
    #[must_use]
    pub fn soul(&self, agent: &str) -> Option<String> {
        if let Some((path, text)) = self.agent_file(agent) {
            let (fields, body) = split_front_matter(&text);
            match fields.get("prompt").map(|value| value.trim()) {
                Some("none") => return Some(String::new()),
                None | Some("") => {}
                Some(other) => log::warn!(
                    "{}: ignoring `prompt: {other}`: only `none` is known",
                    path.display()
                ),
            }
            if !body.trim().is_empty() {
                return Some(body.to_string());
            }
        }
        if agent == DEFAULT_AGENT {
            None
        } else {
            self.soul(DEFAULT_AGENT)
        }
    }
}

#[cfg(test)]
mod tests;
