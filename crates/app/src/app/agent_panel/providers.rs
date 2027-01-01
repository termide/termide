//! The providers and CLI-agent backends a connection is built into.

use std::sync::Arc;

use anyhow::Result;
use termide_agent_acp::{AcpProvider, AcpRuntime};
use termide_agent_core::{AcpConfig, AcpFlavor, Provider};
use termide_agent_providers::{
    AnthropicProvider, Compat, OpenAiCompatProvider, ReasoningEcho, ReasoningParam, Slots,
    SlottedProvider,
};
use termide_config::Connection;
use termide_panel_agent::BackendFactory;

use crate::app::api_keys::{Broker, KeyedProvider};

/// The ACP backend for a CLI-adapter provider (`claude_code`, `codex`,
/// `gemini_cli`): the panel drives the tool's own ACP adapter (Gemini CLI
/// speaks ACP itself), which signs in with the user's CLI
/// login (a subscription or an API key — the adapter's concern, not ours).
/// `None` for any other provider, so the built-in loop is used.
pub(super) fn cli_provider_backend(connection: &Connection, agent: &str) -> Option<BackendFactory> {
    let config = cli_acp_config(connection)?;
    let agent = agent.to_string();
    Some(Arc::new(move |setup: termide_agent_core::BackendSetup| {
        AcpRuntime::start(&agent, &config, setup)
            .map(|runtime| Box::new(runtime) as Box<dyn termide_agent_core::Backend>)
    }) as BackendFactory)
}

/// How the ACP adapter of a CLI-adapter connection runs; `None` for any
/// other provider.
pub(super) fn cli_acp_config(connection: &Connection) -> Option<AcpConfig> {
    // Claude Code takes termide's prompt and tools in place of its own; Codex
    // and Gemini CLI keep their own and have termide's permission mode mapped
    // onto their modes.
    let (package, flag, flavor) = match connection.provider.as_str() {
        "claude_code" => (
            "@agentclientprotocol/claude-agent-acp@latest",
            None,
            AcpFlavor::ClaudeCode,
        ),
        "codex" => (
            "@agentclientprotocol/codex-acp@latest",
            None,
            AcpFlavor::Codex,
        ),
        "gemini_cli" => (
            "@google/gemini-cli@latest",
            Some("--acp"),
            AcpFlavor::GeminiCli,
        ),
        _ => return None,
    };
    // The adapters ship on npm; `npx -y` fetches on first use. `@latest`,
    // because npx otherwise keeps running the copy it fetched first, and an
    // old adapter lists old models (and none at all, for Codex). A power
    // user who wants a pinned binary can point an agent's own `command` at it
    // and pick a compatible provider instead.
    //
    // `--prefer-offline` takes what `@latest` meant at the last look from
    // npm's cache instead of asking the registry at every start, which cost
    // seconds per panel, side call and subagent, and over a minute with the
    // registry out of reach. The look is taken once per process, off the
    // thread, so the next start runs the new release.
    #[cfg(not(test))]
    refresh_adapter(package);
    Some(AcpConfig {
        command: "npx".to_string(),
        args: ["-y", "--prefer-offline", package]
            .into_iter()
            .chain(flag)
            .map(str::to_string)
            .collect(),
        env: context_limit_env(connection),
        timeout_secs: 120,
        flavor,
        context_limit: context_limit(connection),
    })
}

/// The window a CLI agent is limited to: the connection's
/// `context_window_limit`, raised to the least the agent takes; `None` for
/// none, or an agent that cannot be limited.
fn context_limit(connection: &Connection) -> Option<u64> {
    let limit = connection
        .context_window_limit
        .filter(|_| connection.takes_context_limit())?;
    Some(limit.max(connection.min_context_limit().unwrap_or(0)))
}

/// The environment that limits a CLI agent's context window, see
/// [`context_limit`]: Claude Code compacts at
/// `CLAUDE_CODE_AUTO_COMPACT_WINDOW`; Codex takes its window, and compacts
/// at nine tenths of it, from `CODEX_CONFIG`, which its adapter merges into
/// the session's config — over what the user's own `CODEX_CONFIG` holds.
fn context_limit_env(connection: &Connection) -> std::collections::BTreeMap<String, String> {
    let mut env = std::collections::BTreeMap::new();
    let Some(limit) = context_limit(connection) else {
        return env;
    };
    match connection.provider.as_str() {
        "claude_code" => {
            env.insert("CLAUDE_CODE_AUTO_COMPACT_WINDOW".into(), limit.to_string());
        }
        "codex" => {
            let own = std::env::var("CODEX_CONFIG").ok();
            env.insert("CODEX_CONFIG".into(), codex_config(own.as_deref(), limit));
        }
        _ => {}
    }
    env
}

/// `CODEX_CONFIG` holding the user's own (`own`, when it is a JSON object)
/// with the window set to `limit`.
pub(super) fn codex_config(own: Option<&str>, limit: u64) -> String {
    let mut config = own
        .and_then(|own| serde_json::from_str::<serde_json::Value>(own).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}));
    config["model_context_window"] = limit.into();
    config["model_auto_compact_token_limit"] = (limit / 10 * 9).into();
    config.to_string()
}

/// Once per process for each adapter `package`, refresh npm's idea of its
/// `@latest` and fetch a newer release into npx's cache, for the starts that
/// [`cli_acp_config`] makes with `--prefer-offline`. Off the thread and after
/// a delay, so it neither holds up nor races the install of the start that
/// asked for it; a refresh that hangs is killed.
#[cfg(not(test))]
fn refresh_adapter(package: &'static str) {
    use std::collections::HashSet;
    use std::process::{Command, Stdio};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use termide_agent_core::LockExt;

    const DELAY: Duration = Duration::from_secs(60);
    const LIMIT: Duration = Duration::from_secs(300);
    static REFRESHED: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);

    let first = REFRESHED
        .lock_ok()
        .get_or_insert_with(HashSet::new)
        .insert(package);
    if !first {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("termide-adapter-refresh".into())
        .spawn(move || {
            std::thread::sleep(DELAY);
            // The spec must match the starts' so npx keeps one install;
            // `--version` makes the adapter exit once it is in place.
            let child = Command::new("npx")
                .args(["-y", "--prefer-online", package, "--version"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            let mut child = match child {
                Ok(child) => child,
                Err(error) => {
                    log::warn!("cannot refresh {package}: {error}");
                    return;
                }
            };
            let deadline = Instant::now() + LIMIT;
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => return,
                    Ok(None) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_secs(1));
                    }
                    _ => {
                        log::warn!("refreshing {package} took too long; stopped");
                        let _ = child.kill();
                        let _ = child.wait();
                        return;
                    }
                }
            }
        });
    if let Err(error) = spawned {
        log::warn!("cannot refresh {package}: {error}");
    }
}

/// Start an off-thread `list_models` for the settings modal's model dropdown
/// of `connection`. A CLI agent is started for it, as for a side call, and
/// lists the models of its login; the process ends with the fetch. The
/// receiver is polled by the app loop.
/// `api_key` is the key the app could find without asking anyone.
pub(crate) fn spawn_settings_model_fetch(
    connection: &Connection,
    api_key: Option<String>,
) -> Option<std::sync::mpsc::Receiver<Result<SettingsModels, String>>> {
    let (tx, rx) = std::sync::mpsc::channel();
    if connection.is_cli() {
        // A CLI agent offers reasoning levels by model: those of the model
        // the connection pre-selects come with the list.
        let config = cli_acp_config(connection)?;
        let cwd = std::env::current_dir().unwrap_or_default();
        let provider = AcpProvider::new("settings", config, cwd);
        let model = connection.model.clone();
        std::thread::spawn(move || {
            let listed = provider
                .list_models_and_levels(&model)
                .map(|(models, levels)| SettingsModels {
                    models,
                    levels: levels
                        .into_iter()
                        .map(|level| (level.id, level.name))
                        .collect(),
                });
            let _ = tx.send(listed);
        });
    } else {
        let provider = build_provider(connection, api_key);
        std::thread::spawn(move || {
            let listed = provider.list_models().map(|models| SettingsModels {
                models,
                levels: Vec::new(),
            });
            let _ = tx.send(listed);
        });
    }
    Some(rx)
}

/// What the settings window's connection page lists: the models, and a CLI
/// agent's reasoning levels for the pre-selected model (`id`, name).
pub(crate) struct SettingsModels {
    pub(crate) models: Vec<termide_agent_core::ModelInfo>,
    pub(crate) levels: Vec<(String, String)>,
}

/// The provider of connection `name` for a session or a side call: its
/// requests take the connection's slots, which every panel of the process
/// shares (see `max_concurrent_requests`). A CLI agent's is a placeholder
/// that serves no request, so it takes none. A model connection's key is
/// resolved for each call (see `api_keys`).
pub(super) fn connection_provider(name: &str, connection: &Connection) -> Arc<dyn Provider> {
    if connection.is_cli() {
        return build_provider(connection, None);
    }
    if connection.api_key_env_looks_like_key() {
        log::warn!(
            "api_key_env of connection {name} holds what looks like a key, not a variable \
             name; it is not used"
        );
    }
    let provider: Arc<dyn Provider> = Arc::new(KeyedProvider::new(
        name,
        connection,
        build_provider,
        Broker::global(),
    ));
    let slots = Slots::shared(name, connection.max_concurrent_requests as usize);
    Arc::new(SlottedProvider::new(provider, slots))
}

/// The provider `connection` names: the Anthropic Messages API, or the
/// OpenAI-compatible endpoint for everything else. An unknown name falls
/// back to OpenAI-compatible with a warning.
pub(super) fn build_provider(
    connection: &Connection,
    api_key: Option<String>,
) -> Arc<dyn Provider> {
    let settings = connection;
    match settings.provider.as_str() {
        // A CLI-adapter provider runs over ACP; the built-in model provider is
        // unused, but something must be returned. A quiet OpenAI-compatible
        // placeholder avoids the "unknown provider" warning below.
        "claude_code" | "codex" | "gemini_cli" => Arc::new(
            OpenAiCompatProvider::new("agent", settings.base_url.clone()).with_api_key(api_key),
        ),
        "anthropic_compatible" | "anthropic" => {
            // The default base URL points at a local OpenAI server, which is
            // not Anthropic's; use the API root unless the user set another.
            let mut anthropic = if settings.base_url == default_openai_base_url() {
                AnthropicProvider::new("agent")
            } else {
                AnthropicProvider::with_base_url("agent", settings.base_url.clone())
            };
            anthropic = anthropic.with_api_key(api_key);
            anthropic = anthropic.with_attribution(settings.attribution());
            Arc::new(anthropic)
        }
        other => {
            if !other.is_empty()
                && other != "openai_compatible"
                && other != "openai"
                && other != "openai-compatible"
            {
                log::warn!("unknown agent provider {other:?}; using the OpenAI-compatible one");
            }
            Arc::new(
                OpenAiCompatProvider::new("agent", settings.base_url.clone())
                    .with_api_key(api_key)
                    .with_attribution(settings.attribution())
                    .with_compat({
                        let reasoning = reasoning_param(settings);
                        Compat {
                            reasoning,
                            echo: reasoning_echo(settings),
                            prefill_progress: prefill_progress(settings),
                            prompt_cache: asks_for_prompt_cache(settings),
                            ..Compat::default()
                        }
                    }),
            )
        }
    }
}

/// The field an OpenAI-compatible connection takes the reasoning level in.
/// A known hosted API — a fact about the service, not a guess from its
/// address — takes `reasoning_effort`; any other server is taken for one that
/// renders a chat template, whatever its address: llama.cpp on a rented
/// machine is as likely as one at home. A server that refuses the template's
/// `enable_thinking` is asked again without it (see the provider).
pub(super) fn reasoning_param(connection: &Connection) -> ReasoningParam {
    if hosted_api(&connection.base_url).is_some() {
        ReasoningParam::Effort
    } else {
        ReasoningParam::EnableThinking
    }
}

/// How the model's reasoning goes back with the answers of the current turn:
/// a gateway gets it the way it sent it, a vendor's own API, which keeps it or
/// signs the calls instead, not at all, and any other server for its chat
/// template. A server that refuses the field is asked again without it, and
/// one that demands all of it gets all of it (see the provider).
pub(super) fn reasoning_echo(connection: &Connection) -> ReasoningEcho {
    match hosted_api(&connection.base_url) {
        Some(HostedApi::Vendor) => ReasoningEcho::None,
        Some(HostedApi::Gateway) => ReasoningEcho::Gateway,
        None => ReasoningEcho::Template,
    }
}

/// Whether a connection asks its server for prompt-processing progress
/// (llama.cpp's `return_progress`, for a live prefill bar): every server but
/// the hosted APIs, which have none to give. One that refuses the field is
/// asked again without it; others ignore it.
pub(super) fn prefill_progress(connection: &Connection) -> bool {
    hosted_api(&connection.base_url).is_none()
}

/// Whether a connection asks its gateway to cache the prompt of the models
/// that cache only on request (see `Compat::prompt_cache`): OpenRouter, a
/// known service whose Anthropic models need it. Elsewhere a model caches
/// by itself, or the server is not one to ask.
pub(super) fn asks_for_prompt_cache(connection: &Connection) -> bool {
    let host = termide_config::url_host(&connection.base_url);
    host == "openrouter.ai" || host.ends_with(".openrouter.ai")
}

/// Whose models a hosted API serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HostedApi {
    /// The vendor's own.
    Vendor,
    /// Those of many labs.
    Gateway,
}

/// The hosted API at `url`, when it is one known to take `reasoning_effort`.
fn hosted_api(url: &str) -> Option<HostedApi> {
    let host = termide_config::url_host(url);
    [
        ("api.openai.com", HostedApi::Vendor),
        ("generativelanguage.googleapis.com", HostedApi::Vendor),
        ("api.aiapi.network", HostedApi::Gateway),
        ("api.martllm.com", HostedApi::Gateway),
        ("openrouter.ai", HostedApi::Gateway),
        ("api.trustedrouter.com", HostedApi::Gateway),
    ]
    .into_iter()
    .find(|(known, _)| host == *known || host.ends_with(&format!(".{known}")))
    .map(|(_, kind)| kind)
}

/// The shipped default base URL, used to tell "left at default" from "set on
/// purpose" when picking a provider.
fn default_openai_base_url() -> String {
    Connection::default().base_url
}
