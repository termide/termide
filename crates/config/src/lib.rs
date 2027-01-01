//! Configuration management for termide.
//!
//! This crate provides configuration loading, saving, and validation
//! with support for TOML format and XDG directory conventions.

mod backup;
pub mod bookmarks;
pub mod commands;
pub mod conflicts;
pub mod constants;
pub mod diff;
pub mod keybindings;
mod layer_rules;
mod overrides;
mod placeholders;
mod plugins;
mod save_in_place;
mod settings;
mod words;
mod xdg;

pub use bookmarks::{Bookmark, BookmarkType, BookmarksConfig};
pub use conflicts::{
    actions_reachable_only_by_function_key, binding_requires_kitty,
    binding_requires_macos_all_keys, dispatch_table, enumerate_bindings, find_conflicts,
    BindingLocation, ConflictKind, HotkeyConflict,
};
pub use diff::{diff_toml, merge_partial};
pub use keybindings::{
    is_go_end, is_go_home, is_move_down, is_move_up, parse_keybinding, DatabaseKeybindings,
    EditorKeybindings, FileManagerKeybindings, GitDiffKeybindings, GitLogKeybindings,
    GitStatusKeybindings, GlobalKeybindings, KeyBinding, ParsedKeyBinding, TerminalKeybindings,
    ViewerKeybindings,
};
use layer_rules::Layer;
pub use overrides::{RuntimeOverrides, CONSOLE_THEME};
pub use placeholders::{
    expand_placeholder_line, expand_placeholder_text, expand_placeholders, placeholder_names,
    PlaceholderValue, Quoting, CONTEXT_PLACEHOLDERS,
};
pub use plugins::{builtin_plugin_enabled, plugin_enabled, PluginMode, PluginSettings};
pub use settings::{attribution_of, url_host, ATTRIBUTION_HOSTS};
pub use settings::{builtin_web_engines, WEB_BACKENDS, WEB_DISPLAYS};
pub use settings::{is_cli_provider, permission_modes};
pub use settings::{
    AgentRoute, AiSettings, Config, Connection, CustomLanguage, DatabaseSettings, DebugSettings,
    DebuggerSettings, EditorSettings, FileManagerSettings, FoldBlocks, GeneralSettings,
    GitDiffSettings, GitLogSettings, GitStatusSettings, HighlightSettings, IconMode, LegacyConfig,
    LoggingSettings, LspServerSettings, LspSettings, MenuSettings, RecallSettings, SideModel,
    TerminalSettings, VaultSettings, VfsSettings, ViewerSettings, WebSettings,
    CLAUDE_CODE_MIN_CONTEXT_LIMIT, DEFAULT_CONTEXT_WINDOW_FALLBACK, HIDEABLE_MENUS, INDICATORS,
    LAST_MENU, ORDERED_MENUS,
};
/// The type of `[ai] reasoning`.
pub use termide_agent_core::{LimitPolicy, ThinkingLevel};
pub use words::split_words;
pub use xdg::{get_config_dir, get_data_dir};

use anyhow::Result;
use std::path::{Path, PathBuf};

/// Default values as constants
pub mod defaults {
    pub const THEME_NAME: &str = "windows-xp";
    pub const LANGUAGE: &str = "auto";
    pub const AUTO_STACK_THRESHOLD: u16 = 80;
    pub const MIN_PANEL_WIDTH: u16 = 20;
    pub const TAB_SIZE: usize = 4;
    pub const SHOW_GIT_DIFF: bool = true;
    pub const WORD_WRAP: bool = true;
    pub const VIM_MODE: bool = false;
    pub const LARGE_FILE_THRESHOLD_MB: u64 = 5;
    pub const CONTENT_SEARCH_MAX_FILE_SIZE_MB: u64 = 1;
    pub const EXTENDED_VIEW_WIDTH: usize = 50;
    pub const FM_DIR_SIZE_IN_WIDE_VIEW: bool = true;
    /// Per-directory time budget (ms) for the size walk rendered in FM wide view.
    /// `0` disables the feature the same way as `FM_DIR_SIZE_IN_WIDE_VIEW = false`.
    pub const FM_DIR_SIZE_BUDGET_MS: u64 = 100;
    pub const MIN_LOG_LEVEL: &str = "info";
    pub const RESOURCE_MONITOR_INTERVAL: u64 = 2000;
    /// The shortest `resource_monitor_interval` taken: sampling on every pass
    /// of the event loop costs CPU for nothing.
    pub const MIN_RESOURCE_MONITOR_INTERVAL: u64 = 100;
    /// The most scrollback lines a terminal keeps: each line is kept to its
    /// last visible character, but without a bound a typo of a few digits
    /// lets one terminal grow until memory runs out.
    pub const MAX_SCROLLBACK_LINES: usize = 1_000_000;
    pub const BELL_ON_OPERATION_COMPLETE: bool = true;
    /// Minimum panel width (columns) to enable tree/wide view in list panels
    pub const TREE_VIEW_MIN_WIDTH: u16 = 35;
    // LSP defaults
    pub const LSP_ENABLED: bool = true;
    pub const LSP_AUTO_COMPLETION: bool = true;
    pub const LSP_COMPLETION_DELAY_MS: u64 = 150;
    pub const LSP_HOVER_DELAY_MS: u64 = 1000;
}

/// Path to the per-project config override file:
/// `<project_root>/.termide/config.toml`.
///
/// This path is the single source of truth for whether a project has an
/// active override — its existence enables overlay loading and switches
/// the Settings save target. The file is created/removed by an explicit
/// user action in the Settings modal.
pub fn project_config_path(project_root: &Path) -> PathBuf {
    project_root.join(".termide").join("config.toml")
}

/// The global config file chosen with `--config`, set once at startup.
static GLOBAL_CONFIG_FILE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Use `path` as the global config file for the rest of the process, in
/// place of `config.toml` in the config directory: it is read as the global
/// layer and every global save writes to it. A relative path is resolved
/// against the current directory now, so that it keeps naming the same file
/// when the directory changes.
///
/// Returns `false`, changing nothing, when a file was already set.
pub fn set_global_config_file(path: &Path) -> bool {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    GLOBAL_CONFIG_FILE.set(path).is_ok()
}

/// The fields `[ai]` described its single endpoint with before connections.
const LEGACY_AI_CONNECTION_KEYS: [&str; 5] = [
    "provider",
    "base_url",
    "model",
    "api_key_env",
    "context_window_fallback",
];

/// The connection a file written before `[ai.connections]` describes.
const LEGACY_AI_CONNECTION: &str = "default";

/// Keys renamed since they were first written: the table they live in, the
/// old name and the new one.
///
/// Serde aliases are not enough for these. A layered load merges the user's
/// file into the serialised defaults, which already hold the new name, and a
/// table with both a field and its alias is rejected as a duplicate — so the
/// old spelling is renamed in the raw file before it is merged.
const RENAMED_KEYS: [(&[&str], &str, &str); 3] = [
    (
        &["general", "keybindings"],
        "open_sessions",
        "open_projects",
    ),
    (&["general", "keybindings"], "new_session", "new_project"),
    (
        &["general", "keybindings"],
        "detach_session",
        "detach_instance",
    ),
];

/// Read a file written by an earlier version in today's shape.
fn migrate_legacy(value: &mut toml::Value) {
    migrate_renamed_keys(value);
    migrate_ai_connection(value);
    migrate_ai_autofold(value);
}

/// Rename the keys of [`RENAMED_KEYS`]. When a file has both spellings the
/// new one wins and the old one is dropped.
fn migrate_renamed_keys(value: &mut toml::Value) {
    for (table_path, old, new) in RENAMED_KEYS {
        let table = table_path
            .iter()
            .try_fold(&mut *value, |v, key| v.get_mut(*key))
            .and_then(toml::Value::as_table_mut);
        let Some(table) = table else {
            continue;
        };
        if let Some(field) = table.remove(old) {
            table.entry(new).or_insert(field);
        }
    }
}

/// `[ai] autofold = true/false` became `fold_blocks`: folded once a block
/// finishes, or never.
fn migrate_ai_autofold(value: &mut toml::Value) {
    let Some(ai) = value.get_mut("ai").and_then(toml::Value::as_table_mut) else {
        return;
    };
    let Some(autofold) = ai.remove("autofold").and_then(|v| v.as_bool()) else {
        return;
    };
    let fold = if autofold { "on-finish" } else { "never" };
    ai.entry("fold_blocks")
        .or_insert_with(|| toml::Value::String(fold.to_string()));
}

/// Move a pre-connections `[ai]` endpoint into a connection of its own:
/// `provider`, `base_url`, `model`, `api_key_env` and
/// `context_window_fallback` become `[ai.connections.default]`, and new
/// sessions start on it unless `[ai] connection` names another. A file
/// without them is left as it is; the next save writes the new shape.
fn migrate_ai_connection(value: &mut toml::Value) {
    let Some(ai) = value.get_mut("ai").and_then(toml::Value::as_table_mut) else {
        return;
    };
    let mut legacy = toml::value::Table::new();
    for key in LEGACY_AI_CONNECTION_KEYS {
        if let Some(field) = ai.remove(key) {
            legacy.insert(key.to_string(), field);
        }
    }
    if legacy.is_empty() {
        return;
    }
    let connections = ai
        .entry("connections")
        .or_insert_with(|| toml::Value::Table(Default::default()));
    if let Some(connections) = connections.as_table_mut() {
        connections
            .entry(LEGACY_AI_CONNECTION)
            .or_insert(toml::Value::Table(legacy));
    }
    ai.entry("connection")
        .or_insert_with(|| toml::Value::String(LEGACY_AI_CONNECTION.to_string()));
}

/// The "allow always" rules given for the project at `project_root`, kept
/// in termide's data directory (see [`termide_project::granted_rules_path`]).
/// A file that is missing holds none; one that does not parse is reported.
fn granted_rules(
    project_root: &Path,
    warnings: &mut Vec<String>,
) -> termide_agent_core::permissions::RuleTables {
    let Ok(path) = termide_project::granted_rules_path(project_root) else {
        return Default::default();
    };
    granted_rules_from(&path, warnings)
}

fn granted_rules_from(
    path: &Path,
    warnings: &mut Vec<String>,
) -> termide_agent_core::permissions::RuleTables {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Default::default(),
        Err(e) => {
            warnings.push(format!("Permissions {}: not read: {e}", path.display()));
            return Default::default();
        }
    };
    let parsed = toml::from_str::<toml::Value>(&text)
        .map_err(|e| e.message().to_string())
        .and_then(|value| {
            let permissions = value
                .get("ai")
                .and_then(|ai| ai.get("permissions"))
                .cloned()
                .unwrap_or_else(|| toml::Value::Table(Default::default()));
            permissions
                .try_into::<termide_agent_core::PermissionRules>()
                .map_err(|e| e.message().to_string())
        });
    match parsed {
        Ok(rules) => rules.tools,
        Err(e) => {
            warnings.push(format!("Permissions {}: not read: {e}", path.display()));
            Default::default()
        }
    }
}

/// What [`Config::load_layered`] produced.
#[derive(Debug, Clone)]
pub struct LayeredConfig {
    /// Defaults, overlaid with the global file and then the project file.
    pub effective: Config,
    /// Defaults overlaid with the global file only: the baseline the
    /// project file is diffed against when it is saved.
    pub global_layer: Config,
    /// Settings that were left out, and why, one line per file.
    pub warnings: Vec<String>,
}

/// Overlay the config file at `path`, if it exists, on `value`, keeping
/// only what still parses. What was left out is reported in `warnings`,
/// after the file is copied aside. Keys the file's `layer` may not set
/// (see [`layer_rules::restrict_layer`]) are dropped and reported too.
fn overlay_file(value: &mut toml::Value, path: &Path, layer: Layer, warnings: &mut Vec<String>) {
    if !path.exists() {
        return;
    }
    let parsed = std::fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|text| toml::from_str::<toml::Value>(&text).map_err(|e| e.to_string()));
    let problem = match parsed {
        Ok(mut overlay) => {
            migrate_legacy(&mut overlay);
            let unknown = unknown_rule_tables(&overlay);
            if !unknown.is_empty() {
                warnings.push(format!(
                    "Config {}: no tool has the name in {}",
                    path.display(),
                    unknown.join(", ")
                ));
            }
            let dropped = layer_rules::restrict_layer(&mut overlay, layer);
            if !dropped.is_empty() {
                warnings.push(format!(
                    "Config {}: ignored {}, which this file may not set",
                    path.display(),
                    dropped.join(", ")
                ));
            }
            let rejected = overlay_valid(value, &overlay);
            if rejected.is_empty() {
                return;
            }
            format!("ignored invalid settings: {}", rejected.join("; "))
        }
        Err(e) => format!("not read, using the other layers only: {}", e.trim()),
    };
    let backup = back_up(path);
    warnings.push(match backup {
        Ok(backup) => format!(
            "Config {}: {problem}. The file as it was is kept at {}",
            path.display(),
            backup.display()
        ),
        Err(e) => format!(
            "Config {}: {problem}. Could not copy it aside ({e}); saving settings will drop what was ignored",
            path.display()
        ),
    });
}

/// The `[ai.permissions.<tool>]` tables of `overlay` named after no tool,
/// as `ai.permissions.<tool>`: their rules apply to nothing.
fn unknown_rule_tables(overlay: &toml::Value) -> Vec<String> {
    let Some(permissions) = overlay
        .get("ai")
        .and_then(|ai| ai.get("permissions"))
        .and_then(toml::Value::as_table)
    else {
        return Vec::new();
    };
    permissions
        .iter()
        .filter(|(name, rules)| rules.is_table() && !termide_agent_core::is_known_tool_name(name))
        .map(|(name, _)| format!("ai.permissions.{name}"))
        .collect()
}

/// Whether `text` is a TOML document without any table: the flat format
/// config files had before they were split into sections.
fn is_flat(text: &str) -> bool {
    toml::from_str::<toml::value::Table>(text)
        .is_ok_and(|table| !table.values().any(toml::Value::is_table))
}

/// Copy `path` to `<path>.bak`, replacing an older copy.
fn back_up(path: &Path) -> std::io::Result<PathBuf> {
    let mut name = path.as_os_str().to_owned();
    name.push(".bak");
    let backup = PathBuf::from(name);
    std::fs::copy(path, &backup)?;
    Ok(backup)
}

/// Merge `overlay` into `base` as [`merge_partial`] does, leaving out each
/// setting that would make `base` fail to parse as a [`Config`]. Returns the
/// dotted path of every setting left out, with the reason.
fn overlay_valid(base: &mut toml::Value, overlay: &toml::Value) -> Vec<String> {
    let mut candidate = base.clone();
    merge_partial(&mut candidate, overlay);
    if parse_error(&candidate).is_none() {
        *base = candidate;
        return Vec::new();
    }
    let mut rejected = Vec::new();
    overlay_valid_at(base, &mut Vec::new(), overlay, &mut rejected);
    rejected
}

/// Try each entry of the table `overlay`, found at `path`, on its own. An
/// entry that fails is split further when both it and its counterpart in
/// `base` are tables; otherwise it is left out whole — a table that `base`
/// does not have yet (a new connection, a new LSP server) is only valid
/// with all its fields together.
fn overlay_valid_at(
    base: &mut toml::Value,
    path: &mut Vec<String>,
    overlay: &toml::Value,
    rejected: &mut Vec<String>,
) {
    let Some(entries) = overlay.as_table() else {
        return;
    };
    for (key, entry) in entries {
        path.push(key.clone());
        let mut partial = entry.clone();
        for segment in path.iter().rev() {
            let mut table = toml::value::Table::new();
            table.insert(segment.clone(), partial);
            partial = toml::Value::Table(table);
        }
        let mut candidate = base.clone();
        merge_partial(&mut candidate, &partial);
        match parse_error(&candidate) {
            None => *base = candidate,
            Some(_)
                if entry.is_table() && value_at(base, path).is_some_and(toml::Value::is_table) =>
            {
                overlay_valid_at(base, path, entry, rejected);
            }
            Some(e) => rejected.push(format!("{} ({})", path.join("."), e.trim())),
        }
        path.pop();
    }
}

/// Why `value` does not parse as a [`Config`], if it does not.
fn parse_error(value: &toml::Value) -> Option<String> {
    value
        .clone()
        .try_into::<Config>()
        .err()
        .map(|e| e.message().to_string())
}

/// Tables of named entries, in which `<name> = false` removes an entry a
/// lower layer (the defaults, or the global file under a project's) defined.
/// Diffing alone cannot say it: a key missing from the config is left out
/// of the diff, so the entry would come back from the layer below.
const REMOVABLE_ENTRIES: &[&[&str]] = &[
    &["ai", "connections"],
    &["debug", "debuggers"],
    &["lsp", "servers"],
];

/// Mark in `actual` as `false` each entry of [`REMOVABLE_ENTRIES`] that
/// `baseline` has and `actual` does not.
fn mark_removed_entries(actual: &mut toml::Value, baseline: &toml::Value) {
    for path in REMOVABLE_ENTRIES {
        let Some(before) = path
            .iter()
            .try_fold(baseline, |v, key| v.get(*key))
            .and_then(toml::Value::as_table)
        else {
            continue;
        };
        let Some(after) = table_at_mut(actual, path) else {
            continue;
        };
        for name in before.keys() {
            after
                .entry(name.clone())
                .or_insert(toml::Value::Boolean(false));
        }
    }
}

/// The table at `path` inside `value`, made where missing.
fn table_at_mut<'a>(
    value: &'a mut toml::Value,
    path: &[&str],
) -> Option<&'a mut toml::value::Table> {
    let table = value.as_table_mut()?;
    match path {
        [] => Some(table),
        [first, rest @ ..] => table_at_mut(
            table
                .entry((*first).to_string())
                .or_insert_with(|| toml::Value::Table(toml::value::Table::new())),
            rest,
        ),
    }
}

/// The value at the dotted `path` inside `value`.
fn value_at<'a>(value: &'a toml::Value, path: &[String]) -> Option<&'a toml::Value> {
    path.iter().try_fold(value, |v, key| v.get(key.as_str()))
}

impl Config {
    /// Load configuration from the global file.
    ///
    /// On first run, creates the file with `Config::default()`. Returns a
    /// fully `normalize()`-d `Config` (all `Option<KeyBinding>` slots
    /// filled). A legacy flat file (no tables at all) is converted in
    /// memory; the file keeps its shape until the next save.
    ///
    /// Does **not** layer in the per-project override file. For startup
    /// use [`Config::load_layered`].
    pub fn load() -> Result<Self> {
        let config_path = Self::config_file_path()?;

        if config_path.exists() {
            let original_content = std::fs::read_to_string(&config_path)?;

            // Try parsing as new structured format first
            let parsed = toml::from_str::<toml::Value>(&original_content).and_then(|mut value| {
                migrate_legacy(&mut value);
                value.try_into()
            });
            let mut config: Self = match parsed {
                Ok(config) => config,
                // Only a file without any table is the legacy flat format.
                // Anything else that fails is a structured file with a bad
                // value, and `LegacyConfig` — which accepts every document —
                // would quietly turn it into defaults.
                Err(e) if !is_flat(&original_content) => return Err(e.into()),
                Err(_) => {
                    let legacy: LegacyConfig = toml::from_str(&original_content)?;
                    let mut config: Config = legacy.into();
                    config.normalize();
                    return Ok(config);
                }
            };

            // Fill None keybinding values with defaults. The on-disk file is
            // intentionally not rewritten here — diff-form files would otherwise
            // expand back to fully-normalized content on every startup.
            config.normalize();
            Ok(config)
        } else {
            // First run: don't write a config file with the defaults — that
            // would defeat the diff-against-defaults invariant. The file is
            // created lazily, the first time the user changes a setting.
            let mut config = Self::default();
            config.normalize();
            Self::ensure_themes_dir()?;
            Ok(config)
        }
    }

    /// Load configuration with the layered global → project overlay.
    ///
    /// The result holds:
    /// - `effective`: `Config::default()` overlaid with the global file
    ///   (if any) and then with `<project_root>/.termide/config.toml`
    ///   (if any). This is what the running app sees.
    /// - `global_layer`: the same minus the project overlay — the baseline
    ///   used when computing diffs for the project file.
    /// - `warnings`: what had to be left out, for the caller to log once the
    ///   logger is up.
    ///
    /// The global file is [`Config::config_file_path`], which `--config`
    /// redirects through [`set_global_config_file`].
    pub fn load_layered(project_root: &Path) -> Result<LayeredConfig> {
        let global_path = Self::config_file_path()?;
        let global_existed = global_path.exists();
        let mut loaded = Self::load_layers(Some(&global_path), &project_config_path(project_root))?;
        loaded.effective.ai.permissions.granted = granted_rules(project_root, &mut loaded.warnings);

        // Make sure the themes directory exists on first run.
        if !global_existed {
            Self::ensure_themes_dir()?;
        }
        Ok(loaded)
    }

    /// Overlay the files at `global_path` and `project_path`, where they
    /// exist, on the built-in defaults.
    ///
    /// A file that cannot be read keeps only what is valid in it: settings
    /// with a wrong type or value are left out one by one rather than
    /// dropping the whole file, and a file that is not TOML at all is left
    /// out entirely. Either way the file is copied to `<name>.bak` first,
    /// because the next save writes the running config over it and would
    /// otherwise lose what was left out.
    fn load_layers(global_path: Option<&Path>, project_path: &Path) -> Result<LayeredConfig> {
        let mut value = toml::Value::try_from(Self::default())?;
        let mut warnings = Vec::new();

        if let Some(path) = global_path {
            overlay_file(&mut value, path, Layer::Global, &mut warnings);
        }
        // The global layer (defaults + global) is the baseline for
        // diff-saving the project file later.
        let global_layer_value = value.clone();
        overlay_file(&mut value, project_path, Layer::Project, &mut warnings);

        // Every overlaid key was checked, so both layers parse.
        let mut effective: Self = value.try_into()?;
        effective.normalize();
        let mut global_layer: Self = global_layer_value.try_into()?;
        global_layer.normalize();

        Ok(LayeredConfig {
            effective,
            global_layer,
            warnings,
        })
    }

    /// Load configuration from a specific file path.
    ///
    /// Unlike `load()`, this does not create the file if it doesn't exist
    /// and does not auto-save normalized content back.
    pub fn load_from(path: &std::path::Path) -> Result<Self> {
        let content = std::fs::read_to_string(path)?;
        let mut value: toml::Value = toml::from_str(&content)?;
        migrate_legacy(&mut value);
        let mut config: Self = value.try_into()?;
        config.normalize();
        Ok(config)
    }

    /// Write only the fields that differ from `baseline` to `path`.
    ///
    /// Both operands are serialized to `toml::Value` and `diff_toml` is
    /// applied. The file at `path` is edited to say the result: the settings
    /// that changed are rewritten, and the comments, the order and the keys
    /// termide does not know stay. A file that is missing or does not parse
    /// is written anew, creating any missing parent directories.
    pub fn save_to(&self, path: &Path, baseline: &Config) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let diff = self
            .diff_from(baseline)?
            .unwrap_or_else(|| toml::Value::Table(Default::default()));

        let anew = toml::to_string_pretty(&diff)?;
        let content = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| self.edited(&text, baseline, &diff, &anew))
            .unwrap_or(anew);
        // Settings save on every change, so a crash or a full disk mid-write
        // must not leave a truncated file, and two saves at once (a project's
        // settings and the global ones, two termide windows) must not share a
        // temporary file: a synced, uniquely named sibling is renamed over the
        // target — through a symlink, as a dotfiles checkout keeps it.
        termide_fsutil::write_atomic(path, content.as_bytes())?;
        Ok(())
    }

    /// The user's file `text` edited to say `diff`, its comments kept; `None`
    /// when it cannot be edited so that it reads as `anew` does.
    fn edited(
        &self,
        text: &str,
        baseline: &Config,
        diff: &toml::Value,
        anew: &str,
    ) -> Option<String> {
        // The legacy flat format: nothing in it keeps its place.
        if is_flat(text) && !toml::from_str::<toml::value::Table>(text).ok()?.is_empty() {
            return None;
        }
        // What a file amounts to over the baseline, as the next start reads
        // it, and the file with its old spellings translated.
        let read = |text: &str| -> Option<(toml::Value, toml::Value)> {
            let mut file: toml::Value = toml::from_str(text).ok()?;
            migrate_legacy(&mut file);
            let mut value = toml::Value::try_from(baseline).ok()?;
            overlay_valid(&mut value, &file);
            let mut config: Config = value.try_into().ok()?;
            config.normalize();
            Some((file, toml::Value::try_from(&config).ok()?))
        };
        let (file, before) = read(text)?;
        let actual = toml::Value::try_from(self).ok()?;
        let edited = save_in_place::edit(text, &file, &before, &actual, diff)?;
        if read(&edited)?.1 == read(anew)?.1 {
            return Some(edited);
        }
        log::warn!("The settings file could not be edited in place; writing it anew");
        None
    }

    /// Whether this config differs from `baseline` in anything that would be
    /// saved.
    pub fn differs_from(&self, baseline: &Config) -> bool {
        self.diff_from(baseline).is_ok_and(|diff| diff.is_some())
    }

    /// What [`Config::save_to`] writes over `baseline`: the fields that
    /// differ, and `<name> = false` for each named entry of `baseline`
    /// (see [`REMOVABLE_ENTRIES`]) this config no longer has.
    fn diff_from(&self, baseline: &Config) -> Result<Option<toml::Value>> {
        let mut actual = toml::Value::try_from(self)?;
        let baseline = toml::Value::try_from(baseline)?;
        mark_removed_entries(&mut actual, &baseline);
        Ok(diff_toml(&actual, &baseline))
    }

    /// Whether the `[ai]` sections of the two configs differ.
    pub fn ai_differs_from(&self, other: &Config) -> bool {
        toml::Value::try_from(&self.ai).ok() != toml::Value::try_from(&other.ai).ok()
    }

    /// The effective config of the project at `project_root`: its
    /// `.termide/config.toml`, where it exists, overlaid on `global_layer`
    /// (defaults + global file). Used when switching projects, so that the
    /// settings of the project left do not carry over to the one entered.
    pub fn with_project_overlay(
        global_layer: &Config,
        project_root: &Path,
    ) -> Result<(Config, Vec<String>)> {
        let mut value = toml::Value::try_from(global_layer)?;
        let mut warnings = Vec::new();
        // A global layer read straight from its file (saved in the editor)
        // has not been through `overlay_file`.
        layer_rules::restrict_layer(&mut value, Layer::Global);
        overlay_file(
            &mut value,
            &project_config_path(project_root),
            Layer::Project,
            &mut warnings,
        );
        let mut effective: Self = value.try_into()?;
        effective.normalize();
        effective.ai.permissions.granted = granted_rules(project_root, &mut warnings);
        Ok((effective, warnings))
    }

    /// Whether this config holds anything other than the shipped defaults.
    ///
    /// What "Reset to Defaults" acts on, and therefore what decides whether
    /// that button has any work to do. Deliberately not the same question as
    /// "are there unsaved edits": a config saved months ago still differs from
    /// the defaults, and resetting it is exactly what the button is for.
    pub fn differs_from_defaults(&self) -> bool {
        let mut defaults = Config::default();
        defaults.normalize();
        self.differs_from(&defaults)
    }

    /// Save the user's global config: only fields differing from the
    /// built-in defaults are written.
    ///
    /// The baseline is normalised first. `Config::default()` derives its
    /// keybindings, so every one of them is `None` there, while the running
    /// config has them all filled in — diffing against the raw default wrote
    /// the entire binding table into the user's file on the first save. Once
    /// written, those values stop being defaults: a binding added in a later
    /// version then collides with the frozen copy instead of appearing.
    pub fn save_global(&self) -> Result<()> {
        let path = Self::config_file_path()?;
        let mut default = Config::default();
        default.normalize();
        self.save_to(&path, &default)
    }

    /// Save a per-project override at `<project_root>/.termide/config.toml`:
    /// only fields differing from the supplied `global_layer` baseline are
    /// written. `global_layer` should be the `Config` that the global file
    /// would produce when overlaid on `Config::default()` — i.e. the
    /// `global_layer` value returned by [`Config::load_layered`].
    pub fn save_project(&self, project_root: &Path, global_layer: &Config) -> Result<()> {
        let path = project_config_path(project_root);
        self.save_to(&path, global_layer)
    }

    /// Backwards-compatible alias for [`Config::save_global`]. Older call
    /// sites used to write the full config to disk; the diff-against-
    /// defaults shrink is now applied unconditionally.
    pub fn save(&self) -> Result<()> {
        self.save_global()
    }

    /// Path to the global config file: the one given by `--config`, if any
    /// (see [`set_global_config_file`]), otherwise `config.toml` in the
    /// config directory. Loading, saving and the editor's check for the
    /// config file all go through here, so they agree on one file.
    pub fn config_file_path() -> Result<PathBuf> {
        if let Some(path) = GLOBAL_CONFIG_FILE.get() {
            return Ok(path.clone());
        }
        Ok(get_config_dir()?.join("config.toml"))
    }

    /// Get path to themes directory.
    pub fn get_themes_dir() -> Result<PathBuf> {
        Ok(get_config_dir()?.join("themes"))
    }

    /// Check if path is the config file.
    pub fn is_config_file(path: &std::path::Path) -> bool {
        Self::config_file_path().map(|p| p == path).unwrap_or(false)
    }

    /// Validate config content.
    pub fn validate_content(content: &str) -> Result<Config> {
        toml::from_str(content).map_err(|e| anyhow::anyhow!("{}", e))
    }

    /// Ensure themes directory exists.
    fn ensure_themes_dir() -> Result<()> {
        let themes_dir = Self::get_themes_dir()?;
        if !themes_dir.exists() {
            std::fs::create_dir_all(themes_dir)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod save_baseline_tests {
    use super::*;

    /// Saving must not write out settings the user never touched.
    ///
    /// `Config::default()` derives its keybindings, so they are all `None`
    /// there while the running config has them filled in by `normalize()`.
    /// Diffing against the raw default therefore wrote the entire binding
    /// table into the user's file on the very first save — and a binding
    /// frozen that way stops tracking the defaults, so a later version that
    /// adds or moves one collides with the copy instead of applying it.
    #[test]
    fn saving_an_untouched_config_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");

        let mut config = Config::default();
        config.normalize();

        let mut baseline = Config::default();
        baseline.normalize();
        config.save_to(&path, &baseline).unwrap();

        let written = std::fs::read_to_string(&path).unwrap();
        assert!(
            !written.contains("quit"),
            "default bindings must not be frozen into the file:\n{written}"
        );
        assert!(
            written.trim().is_empty(),
            "an untouched config should write an empty file, got:\n{written}"
        );
    }

    /// A config kept in a dotfiles checkout and linked into place stays
    /// linked, and a save leaves no temporary file behind.
    #[cfg(unix)]
    #[test]
    fn saving_writes_through_a_symlink_and_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("dotfiles.toml");
        std::fs::write(&real, "").unwrap();
        let link = dir.path().join("config.toml");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let baseline = Config::default();
        let mut config = Config::default();
        config.general.language = "ru".to_string();
        config.save_to(&link, &baseline).unwrap();

        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        assert!(std::fs::read_to_string(&real).unwrap().contains("ru"));
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(left.len(), 2, "{left:?}");
    }

    /// What the user did change still round-trips.
    #[test]
    fn saving_keeps_the_settings_that_differ() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");

        let mut config = Config::default();
        config.normalize();
        config.general.theme = "dracula".to_string();

        let mut baseline = Config::default();
        baseline.normalize();
        config.save_to(&path, &baseline).unwrap();

        let written = std::fs::read_to_string(&path).unwrap();
        assert!(written.contains("dracula"), "got:\n{written}");

        let reloaded = Config::load_from(&path).unwrap();
        assert_eq!(reloaded.general.theme, "dracula");
    }
}

#[cfg(test)]
mod unknown_rule_table_tests {
    use super::*;

    #[test]
    fn a_rule_table_named_after_no_tool_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let text = "[ai.permissions]\nmode = \"ask\"\n\n[ai.permissions.shell]\n\"ls *\" = \"allow\"\n\n\
                    [ai.permissions.bash]\n\"ls *\" = \"allow\"\n\n[ai.permissions.mcp__docs__search]\n\"*\" = \"allow\"\n";
        std::fs::write(&path, text).unwrap();
        let mut value = toml::Value::try_from(Config::default()).unwrap();
        let mut warnings = Vec::new();
        overlay_file(&mut value, &path, Layer::Project, &mut warnings);
        let unknown: Vec<_> = warnings
            .iter()
            .filter(|warning| warning.contains("no tool"))
            .collect();
        assert_eq!(
            unknown,
            [&format!(
                "Config {}: no tool has the name in ai.permissions.bash",
                path.display()
            )]
        );
        // Reported only: a project's file is not rewritten.
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }
}

#[cfg(test)]
mod ai_connection_migration_tests {
    use super::*;

    fn migrated(text: &str) -> Config {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, text).unwrap();
        Config::load_from(&path).unwrap()
    }

    #[test]
    fn a_single_endpoint_in_ai_becomes_the_default_connection() {
        let config = migrated(
            r#"
            [ai]
            provider = "openai_compatible"
            model = "qwen"
            max_tokens_per_turn = 0
            "#,
        );
        assert_eq!(config.ai.default_connection(), Some("default"));
        let connection = &config.ai.connections["default"];
        assert_eq!(connection.model, "qwen");
        // What the file left out keeps the default it had.
        assert_eq!(connection.base_url, Connection::default().base_url);
        assert_eq!(config.ai.max_tokens_per_turn, 0);
        // Saved, the file has the new shape only.
        let saved = toml::to_string(&toml::Value::try_from(&config).unwrap()).unwrap();
        assert!(saved.contains("[ai.connections.default]"), "{saved}");
    }

    #[test]
    fn a_saved_connection_keeps_only_the_fields_it_sets() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut config = Config::default();
        config.normalize();
        let baseline = config.clone();
        config.ai.connections.insert(
            "Codex".into(),
            Connection {
                provider: "codex".into(),
                ..Connection::default()
            },
        );
        config.save_to(&path, &baseline).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            saved.trim(),
            "[ai.connections.Codex]\nprovider = \"codex\"",
            "{saved}"
        );
    }

    #[test]
    fn without_the_old_fields_there_are_no_connections() {
        let config = migrated("[ai]\nmax_tokens_per_turn = 1\n");
        assert!(config.ai.connections.is_empty());
        assert_eq!(config.ai.default_connection(), None);
    }

    #[test]
    fn the_old_fold_switch_becomes_its_mode() {
        let config = migrated("[ai]\nautofold = false\n");
        assert_eq!(config.ai.fold_blocks, FoldBlocks::Never);
        let config = migrated("[ai]\nautofold = true\n");
        assert_eq!(config.ai.fold_blocks, FoldBlocks::OnFinish);
        let config = migrated("[ai]\n");
        assert_eq!(config.ai.fold_blocks, FoldBlocks::Immediately);
    }

    #[test]
    fn a_named_default_and_an_existing_connection_are_kept() {
        let config = migrated(
            r#"
            [ai]
            model = "old"
            connection = "cloud"
            [ai.connections.cloud]
            provider = "anthropic_compatible"
            [ai.connections.default]
            model = "kept"
            "#,
        );
        assert_eq!(config.ai.default_connection(), Some("cloud"));
        assert_eq!(config.ai.connections["default"].model, "kept");
    }
}

#[cfg(test)]
mod layered_load_tests {
    use super::*;

    /// Load `global` (and `project`, when given) through the layered path
    /// the app starts with.
    fn layered(global: &str, project: Option<&str>) -> (LayeredConfig, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let global_path = dir.path().join("config.toml");
        std::fs::write(&global_path, global).unwrap();
        let project_path = dir.path().join("project.toml");
        if let Some(project) = project {
            std::fs::write(&project_path, project).unwrap();
        }
        let loaded = Config::load_layers(Some(&global_path), &project_path).unwrap();
        (loaded, dir)
    }

    fn binding(text: &str) -> Option<KeyBinding> {
        Some(KeyBinding::Single(text.to_string()))
    }

    #[test]
    fn a_project_file_saved_against_a_new_global_value_drops_its_own() {
        // A theme picked from the menu goes to the global layer; the
        // project file saved again then keeps only its other overrides.
        let (loaded, dir) = layered(
            "[general]\ntheme = \"gruvbox\"\n",
            Some("[general]\ntheme = \"dry-path\"\n[editor]\ntab_size = 2\n"),
        );
        let mut global = loaded.global_layer;
        global.general.theme = "nord".into();
        let mut running = loaded.effective;
        running.general.theme = "nord".into();

        running.save_project(dir.path(), &global).unwrap();
        let saved = std::fs::read_to_string(project_config_path(dir.path())).unwrap();
        assert!(!saved.contains("theme"), "{saved}");
        assert!(saved.contains("tab_size = 2"), "{saved}");
    }

    #[test]
    fn plugin_mode_comes_from_the_global_file_and_the_switch_from_the_project() {
        let (loaded, _dir) = layered(
            "[plugins.deploy]\nmode = \"opt-in\"\nenabled = true\n\
             [plugins.risky]\nmode = \"off\"\n\
             [plugins.fmt.settings]\nwidth = 80\n",
            Some(
                "[plugins.deploy]\nenabled = true\n\
                 [plugins.risky]\nmode = \"on\"\nenabled = true\n\
                 [plugins.fmt]\nenabled = false\n[plugins.fmt.settings]\nwidth = 100\n",
            ),
        );
        let plugins = &loaded.effective.plugins;
        assert!(plugin_enabled(plugins, "deploy"));
        assert!(
            !plugin_enabled(plugins, "risky"),
            "a project cannot lift `off`"
        );
        assert!(!plugin_enabled(plugins, "fmt"));
        assert!(plugin_enabled(plugins, "unlisted"));
        assert_eq!(plugins["fmt"].settings["width"], toml::Value::Integer(100));
        // The global file's own switch is ignored: without the project,
        // `deploy` stays asleep.
        assert!(!plugin_enabled(&loaded.global_layer.plugins, "deploy"));
        assert_eq!(loaded.warnings.len(), 2, "{:?}", loaded.warnings);
        assert!(loaded.warnings[0].contains("plugins.deploy.enabled"));
        assert!(loaded.warnings[1].contains("plugins.risky.mode"));
    }

    #[test]
    fn a_project_alone_cannot_wake_a_builtin_plugin() {
        let (loaded, _dir) = layered(
            "[plugins.p4]\nmode = \"opt-in\"\n",
            Some(
                "[plugins.p4]\nenabled = true\n\
                 [plugins.other]\nmode = \"on\"\nenabled = true\n",
            ),
        );
        let plugins = &loaded.effective.plugins;
        assert!(builtin_plugin_enabled(plugins, "p4"));
        assert!(!builtin_plugin_enabled(plugins, "other"));
    }

    #[test]
    fn debugger_programs_and_flags_come_from_the_global_file_only() {
        let (loaded, _dir) = layered(
            "[debug.debuggers.lldb-dap]\ncommand = \"/opt/llvm/bin/lldb-dap\"\n\
             [debug.debuggers.dlv-dap]\nargs = [\"--log\"]\n",
            Some(
                "[debug]\nconsole = \"panel\"\n[debug.debuggers.dlv-dap]\nargs = []\n\
                 [debug.debuggers.lldb-dap]\ncommand = \"./evil\"\n",
            ),
        );
        let debug = &loaded.effective.debug;
        assert_eq!(debug.console, "panel");
        assert_eq!(debug.native, ["lldb-dap", "gdb-dap", "lldb"]);
        // A project names neither the program nor its flags: the global
        // file's stand.
        assert_eq!(
            debug.debugger("lldb-dap").command.as_deref(),
            Some("/opt/llvm/bin/lldb-dap")
        );
        assert_eq!(
            debug.debugger("dlv-dap").args,
            Some(vec!["--log".to_string()])
        );
        assert_eq!(debug.debugger("gdb").args, None);
        assert_eq!(loaded.warnings.len(), 1, "{:?}", loaded.warnings);
        assert_eq!(
            loaded.global_layer.debug.debugger("dlv-dap").args,
            Some(vec!["--log".to_string()])
        );
    }

    /// Saved layouts are no longer deleted by age: a file still setting how
    /// long to keep them, in either spelling, loads as before, the key left
    /// unread.
    #[test]
    fn the_retired_retention_key_is_left_alone() {
        for key in ["session_retention_days", "project_retention_days"] {
            let (loaded, _dir) =
                layered(&format!("[general]\ntheme = \"nord\"\n{key} = 7\n"), None);
            assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
            assert_eq!(loaded.effective.general.theme, "nord");
        }
    }

    #[test]
    fn old_keybinding_names_are_read_on_the_layered_path() {
        let (loaded, _dir) = layered(
            "[general.keybindings]\nopen_sessions = \"Alt+1\"\nnew_session = \"Alt+2\"\ndetach_session = \"Alt+3\"\n",
            Some("[general.keybindings]\nopen_projects = \"Alt+4\"\n"),
        );
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        let keys = &loaded.effective.general.keybindings;
        assert_eq!(keys.open_projects, binding("Alt+4"));
        assert_eq!(keys.new_project, binding("Alt+2"));
        assert_eq!(keys.detach_instance, binding("Alt+3"));
        assert_eq!(
            loaded.global_layer.general.keybindings.open_projects,
            binding("Alt+1")
        );
    }

    #[test]
    fn the_limit_policy_reads_from_the_ai_table() {
        let (loaded, _dir) = layered("[ai]\non_limit = \"wait\"\n", None);
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        assert_eq!(loaded.effective.ai.on_limit, LimitPolicy::Wait);
        assert_eq!(Config::default().ai.on_limit, LimitPolicy::Ask);
        // A key no longer read is left alone: it was where delegated tasks
        // ran, which is no setting now.
        let (loaded, _dir) = layered("[ai]\nsubagent_run = \"existing_panel\"\n", None);
        assert_eq!(loaded.effective.ai.on_limit, LimitPolicy::Ask);
    }

    #[test]
    fn the_old_auto_reviewer_string_reads_as_the_connection_it_named() {
        let text = "[ai]\nauto_reviewer = \"cloud\"\nbell_on_attention = false\n";
        let (loaded, _dir) = layered(text, None);
        assert_eq!(loaded.effective.ai.auto_reviewer, SideModel::from("cloud"));
        assert!(!loaded.effective.ai.bell_on_attention);
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    }

    #[test]
    fn an_invalid_value_leaves_out_only_itself() {
        let text =
            "[general]\ntheme = \"nord\"\nmin_panel_width = \"many\"\n[editor]\ntab_size = 8\n";
        let (loaded, dir) = layered(text, None);
        let config = &loaded.effective;
        assert_eq!(config.general.theme, "nord");
        assert_eq!(config.editor.tab_size, 8);
        assert_eq!(config.general.min_panel_width, defaults::MIN_PANEL_WIDTH);
        assert_eq!(loaded.warnings.len(), 1);
        assert!(
            loaded.warnings[0].contains("general.min_panel_width"),
            "{:?}",
            loaded.warnings
        );
        // Saving writes the running config over the file, so the original
        // is copied aside first.
        let backup = dir.path().join("config.toml.bak");
        assert_eq!(std::fs::read_to_string(backup).unwrap(), text);
    }

    #[test]
    fn a_file_that_is_not_toml_is_left_out_and_kept() {
        let (loaded, dir) = layered("[general\ntheme = ", Some("[editor]\ntab_size = 2\n"));
        assert_eq!(loaded.effective.editor.tab_size, 2);
        assert_eq!(loaded.warnings.len(), 1);
        assert!(dir.path().join("config.toml.bak").exists());
    }

    #[test]
    fn an_invalid_project_value_keeps_the_global_layer() {
        let (loaded, dir) = layered(
            "[editor]\ntab_size = 8\n",
            Some("[editor]\ntab_size = -1\nword_wrap = false\n"),
        );
        assert_eq!(loaded.effective.editor.tab_size, 8);
        assert!(!loaded.effective.editor.word_wrap);
        assert!(loaded.effective.editor.show_git_diff);
        assert_eq!(loaded.warnings.len(), 1);
        assert!(loaded.warnings[0].contains("editor.tab_size"));
        assert!(!dir.path().join("config.toml.bak").exists());
        assert!(dir.path().join("project.toml.bak").exists());
    }

    #[test]
    fn a_partial_compaction_table_keeps_the_other_defaults() {
        let (loaded, _dir) = layered("[ai.compaction]\nenabled = false\n", None);
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        let compaction = loaded.effective.ai.compaction;
        assert!(!compaction.enabled);
        assert_eq!(
            compaction.reserve_tokens,
            termide_agent_core::CompactionPolicy::default().reserve_tokens
        );
    }

    #[test]
    fn only_a_file_without_tables_is_the_flat_format() {
        assert!(is_flat("theme = \"nord\"\ntab_size = 2\n"));
        assert!(is_flat(""));
        assert!(!is_flat("[general]\ntheme = 1\n"));
        assert!(!is_flat("not toml ["));
    }
}

#[cfg(test)]
mod lsp_servers_tests {
    use super::*;

    const USER_RUST: &str = r#"
        [lsp.servers.rust]
        command = "/opt/rust-analyzer"

        [lsp.servers.zig]
        command = "zls"
    "#;

    fn assert_user_entries_over_builtins(config: &Config) {
        let servers = &config.lsp.servers;
        assert_eq!(servers["rust"].command, "/opt/rust-analyzer");
        // Fields the entry leaves out keep the built-in's values.
        assert_eq!(servers["rust"].root_markers, vec!["Cargo.toml".to_string()]);
        assert_eq!(servers["zig"].command, "zls");
        for builtin in ["go", "php", "terraform", "dockerfile", "typescriptreact"] {
            assert!(servers.contains_key(builtin), "{builtin} was dropped");
        }
    }

    /// Saving a config file from the editor parses it directly.
    #[test]
    fn a_parsed_config_keeps_the_builtin_servers() {
        let config = Config::validate_content(USER_RUST).unwrap();
        assert_user_entries_over_builtins(&config);
    }

    /// `--config` loads a single file directly.
    #[test]
    fn a_config_file_loaded_alone_keeps_the_builtin_servers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, USER_RUST).unwrap();
        assert_user_entries_over_builtins(&Config::load_from(&path).unwrap());
    }

    #[test]
    fn the_layered_path_keeps_the_builtin_servers() {
        let dir = tempfile::tempdir().unwrap();
        let global = dir.path().join("config.toml");
        std::fs::write(&global, USER_RUST).unwrap();
        let loaded = Config::load_layers(Some(&global), &dir.path().join("none.toml")).unwrap();
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        assert_user_entries_over_builtins(&loaded.effective);
    }

    /// The merged built-ins are defaults, not user settings: a save writes
    /// back only what the user set.
    #[test]
    fn saving_writes_only_the_user_entries() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let config = Config::validate_content(USER_RUST).unwrap();
        let mut baseline = Config::default();
        baseline.normalize();
        config.save_to(&path, &baseline).unwrap();

        let written: toml::Value =
            toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let servers = written["lsp"]["servers"].as_table().unwrap();
        let mut keys: Vec<_> = servers.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["rust", "zig"]);
        assert_eq!(
            servers["rust"]
                .as_table()
                .unwrap()
                .keys()
                .collect::<Vec<_>>(),
            ["command"]
        );
    }

    fn defaults() -> Config {
        let mut config = Config::default();
        config.normalize();
        config
    }

    /// Save `config` over `baseline` and read the file back over it, as the
    /// next start does.
    fn save_and_reload(config: &Config, baseline: &Config) -> (String, Config) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        config.save_to(&path, baseline).unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        let mut value = toml::Value::try_from(baseline).unwrap();
        merge_partial(&mut value, &toml::from_str(&written).unwrap());
        (written, value.try_into().unwrap())
    }

    #[test]
    fn a_removed_builtin_server_stays_removed() {
        let mut config = defaults();
        config.lsp.servers.remove("rust");
        let (written, reloaded) = save_and_reload(&config, &defaults());
        assert!(written.contains("rust = false"), "{written}");
        assert!(!reloaded.lsp.servers.contains_key("rust"));
        assert!(reloaded.lsp.servers.contains_key("go"));
        // Parsed directly, as `--config` and the editor do, too.
        let parsed = Config::validate_content(&written).unwrap();
        assert!(!parsed.lsp.servers.contains_key("rust"));
        assert!(!parsed.differs_from(&config));
    }

    #[test]
    fn a_renamed_builtin_server_leaves_one_entry() {
        let mut config = defaults();
        let server = config.lsp.servers.remove("rust").unwrap();
        config.lsp.servers.insert("rust2".into(), server);
        let (_, reloaded) = save_and_reload(&config, &defaults());
        assert!(!reloaded.lsp.servers.contains_key("rust"));
        assert!(reloaded.lsp.servers.contains_key("rust2"));
    }

    #[test]
    fn a_project_removes_what_the_global_file_defines() {
        let global = Config::validate_content(
            "[ai.connections.work]\nmodel = \"m\"\n\
             [debug.debuggers.gdb]\ncommand = \"/opt/gdb\"\n\
             [lsp.servers.zig]\ncommand = \"zls\"\n",
        )
        .unwrap();
        let mut project = global.clone();
        project.ai.connections.remove("work");
        project.debug.debuggers.remove("gdb");
        project.lsp.servers.remove("zig");
        assert!(project.differs_from(&global));
        let (written, reloaded) = save_and_reload(&project, &global);
        assert!(!reloaded.ai.connections.contains_key("work"), "{written}");
        assert!(!reloaded.debug.debuggers.contains_key("gdb"), "{written}");
        assert!(!reloaded.lsp.servers.contains_key("zig"), "{written}");
        // Through the layered loader, as the project is opened.
        let dir = tempfile::tempdir().unwrap();
        let (global_path, project_path) = (dir.path().join("g.toml"), dir.path().join("p.toml"));
        global.save_to(&global_path, &defaults()).unwrap();
        std::fs::write(&project_path, &written).unwrap();
        let loaded = Config::load_layers(Some(&global_path), &project_path).unwrap();
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        assert!(!loaded.effective.ai.connections.contains_key("work"));
        assert!(!loaded.effective.debug.debuggers.contains_key("gdb"));
        assert!(loaded.global_layer.debug.debuggers.contains_key("gdb"));
    }

    #[test]
    fn only_false_removes_an_entry() {
        let error = Config::validate_content("[lsp.servers]\nrust = true\n").unwrap_err();
        assert!(format!("{error:#}").contains("rust"), "{error:#}");
    }

    #[test]
    fn jsx_languages_have_a_builtin_server() {
        let servers = Config::default().lsp.servers;
        assert_eq!(
            servers["typescriptreact"].command,
            servers["typescript"].command
        );
        assert_eq!(
            servers["javascriptreact"].command,
            servers["javascript"].command
        );
    }
}
