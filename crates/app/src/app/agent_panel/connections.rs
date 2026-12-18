//! The connection a panel runs on, the connections it can switch to, and
//! the side models picked on them.

use std::sync::{Arc, PoisonError};

use anyhow::Result;
use termide_agent_acp::AcpProvider;
use termide_agent_core::{
    AgentDirs, CancelToken, ModelChoice, ModelSpec, Provider, ReviewerSetup, Session, SideModels,
    ThinkingLevel,
};
use termide_agent_providers::Slots;
use termide_config::{AiSettings, Connection};
use termide_panel_agent::{ConnectionCatalog, ConnectionChoice, ConnectionEntry};

use super::providers::{cli_acp_config, cli_provider_backend, connection_provider};
use super::{peers, terminals};

/// Builds a named agent and runs it to completion as a subagent: the engine
/// behind the `start_session` tool. It shares the provider and the permission rules
/// with the panel, but has no one to prompt, so anything the rules and mode
/// do not already allow is refused.
/// The provider the panel runs on right now, with its model and context
/// window: what a delegated task inherits. A profile switch updates it.
#[derive(Clone)]
pub(super) struct Active {
    /// The connection's name, whose `subagents` field picks where a
    /// delegated task runs.
    pub(super) connection: String,
    /// The connection's provider kind: a CLI agent's `provider` is only a
    /// placeholder, which no subagent can run on.
    pub(super) kind: String,
    pub(super) provider: Arc<dyn Provider>,
    pub(super) model: String,
    pub(super) context_window: u64,
    /// The connection's reasoning budget, see `Connection::reasoning_budget`.
    pub(super) reasoning_budget: Option<u64>,
}

pub(super) type ActiveSlot = Arc<std::sync::RwLock<Active>>;

/// The `[ai]` settings as last applied while termide runs. A panel's
/// connection picker reads them from here, so a connection added in the
/// settings modal is offered by the panels already open; `None` until the
/// settings change after startup. Global because panels restored from a
/// layout are built away from the `App`.
pub(super) static APPLIED_AI: std::sync::RwLock<Option<AiSettings>> = std::sync::RwLock::new(None);

/// Run the agent's commands in the shell picked for terminals, `configured`
/// (`terminal.default_shell`), or the one found when none is.
pub(crate) fn publish_shell(configured: Option<&str>) {
    terminals::agent_terminals().set_shell(configured);
}

/// Record `settings` as the applied `[ai]` settings for open panels.
pub(crate) fn publish_ai_settings(settings: &AiSettings) {
    *APPLIED_AI.write().unwrap_or_else(PoisonError::into_inner) = Some(settings.clone());
    terminals::agent_terminals().set_limit(settings.max_terminal_sessions);
    peers::set_hop_limit(settings.max_agent_messages);
    // A limit changed in the settings reaches the requests already queued.
    for (name, connection) in &settings.connections {
        if !connection.is_cli() {
            let _ = Slots::shared(name, connection.max_concurrent_requests as usize);
        }
    }
}

/// The settings applied last, else `built_with`, those a panel was built with.
pub(super) fn applied_ai_settings(built_with: &AiSettings) -> AiSettings {
    APPLIED_AI
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or_else(|| built_with.clone())
}

/// The connections of `[ai]` for the panel's picker, built on demand.
pub(super) struct AiConnections {
    /// The settings the panel was built with, until others are applied.
    pub(super) settings: AiSettings,
    /// Where the reviewer's texts come from.
    pub(super) dirs: AgentDirs,
    /// Shared with the subagent runner, so a switch reaches delegated tasks.
    pub(super) active: ActiveSlot,
}

impl AiConnections {
    /// The settings applied last, else those the panel was built with.
    fn settings(&self) -> AiSettings {
        applied_ai_settings(&self.settings)
    }
}

impl ConnectionCatalog for AiConnections {
    fn list(&self) -> Vec<ConnectionEntry> {
        self.settings()
            .connections
            .iter()
            .map(|(name, connection)| ConnectionEntry {
                name: name.clone(),
                kind: connection.provider.clone(),
                model: connection.model.clone(),
            })
            .collect()
    }

    /// Built for an agent routed to it, with the route's model and
    /// reasoning level in place of the connection's own.
    fn build(&self, name: &str, agent: &str) -> Option<ConnectionChoice> {
        let settings = self.settings();
        let routed = panel_route(&settings, &self.dirs, agent);
        let on_route = routed.connection == name;
        let mut connection = settings.connections.get(name)?.clone();
        let mut thinking = None;
        if on_route {
            if !routed.model.is_empty() {
                connection.model = routed.model.clone();
            }
            if !routed.reasoning.is_empty() {
                if connection.is_cli() {
                    connection.reasoning = routed.reasoning.clone();
                } else {
                    thinking = loop_thinking(agent, &routed.reasoning);
                }
            }
        }
        let connection = &connection;
        Some(ConnectionChoice {
            name: name.to_string(),
            kind: connection.provider.clone(),
            provider: connection_provider(name, connection),
            model: connection.model.clone(),
            context_window: connection.effective_context_window(),
            backend: cli_provider_backend(connection, agent),
            reviewer: reviewer_setup(&settings, &self.dirs, name),
            side_models: side_models(&settings),
            settings: connection.clone(),
            thinking,
        })
    }

    /// The connection of the agent's route, when one exists to move to.
    fn connection_of(&self, agent: &str) -> Option<String> {
        let settings = self.settings();
        let routed = panel_route(&settings, &self.dirs, agent);
        if routed.connection.is_empty() {
            return None;
        }
        if !settings.connections.contains_key(&routed.connection) {
            log::warn!(
                "agent {agent} is routed to connection {}, which is not configured",
                routed.connection
            );
            return None;
        }
        Some(routed.connection)
    }

    /// The route's model and level on connection `name`, where the panel
    /// stays: the route names it, or names no connection. A level a CLI
    /// agent names its own way waits for the agent's next start there.
    fn route_here(&self, name: &str, agent: &str) -> termide_panel_agent::RouteHere {
        let settings = self.settings();
        let routed = panel_route(&settings, &self.dirs, agent);
        let named = !routed.connection.is_empty();
        if named && !settings.connections.contains_key(&routed.connection) {
            return termide_panel_agent::RouteHere {
                missing: Some(routed.connection),
                ..Default::default()
            };
        }
        let Some(connection) = settings.connections.get(name) else {
            return termide_panel_agent::RouteHere::default();
        };
        if named && routed.connection != name {
            return termide_panel_agent::RouteHere::default();
        }
        termide_panel_agent::RouteHere {
            model: (!routed.model.is_empty()).then_some(routed.model),
            thinking: if routed.reasoning.is_empty() || connection.is_cli() {
                None
            } else {
                loop_thinking(agent, &routed.reasoning)
            },
            missing: None,
        }
    }

    fn activate(&self, choice: &ConnectionChoice) {
        *self.active.write().unwrap_or_else(PoisonError::into_inner) = Active {
            connection: choice.name.clone(),
            kind: choice.kind.clone(),
            provider: Arc::clone(&choice.provider),
            model: choice.model.clone(),
            context_window: choice.context_window,
            reasoning_budget: choice.settings.reasoning_budget(),
        };
    }
}

/// `reasoning` of `agent`'s route as a level of termide's loop; one that is
/// none is left out, with a warning.
fn loop_thinking(agent: &str, reasoning: &str) -> Option<ThinkingLevel> {
    let thinking = ThinkingLevel::parse(reasoning);
    if thinking.is_none() {
        log::warn!("agent {agent}: reasoning {reasoning} is no level of termide's loop");
    }
    thinking
}

/// Where a panel switched to `agent` runs: the user's `[ai.agents.<agent>]`
/// over the agent's `AGENT.md`. The subagents' keys do not count — they say
/// where a session hands its tasks, not where it runs itself.
pub(super) fn panel_route(
    settings: &AiSettings,
    dirs: &AgentDirs,
    agent: &str,
) -> termide_config::AgentRoute {
    let defined = super::delegate::defined_route(&dirs.agent(agent));
    settings
        .agents
        .get(agent)
        .cloned()
        .unwrap_or_default()
        .over(&defined.trimmed())
}

/// The connection new sessions start on, if there is any.
pub(super) fn usable_connection(settings: &AiSettings) -> Option<(&str, &Connection)> {
    let name = settings.default_connection()?;
    Some((name, &settings.connections[name]))
}

/// `model`, or — left empty, to the provider — the first model the provider
/// lists; `None` when it lists none. Blocks on the request, so it runs on a
/// worker thread.
pub(super) fn resolve_model(provider: &dyn Provider, model: &str) -> Option<String> {
    if !model.trim().is_empty() {
        return Some(model.to_string());
    }
    provider
        .list_models()
        .ok()?
        .into_iter()
        .next()
        .map(|model| model.id)
}

/// The connection `session` runs on: the one it recorded while that still
/// exists, else the one new sessions start on.
///
/// The model and the window are the ones the log's last `model_change` on
/// that branch recorded, not what the connection holds today: the connection
/// is read anew, and a model picked by hand or an endpoint's list changed
/// since the session got there. The configured model stands in only when the
/// log recorded none — a connection left empty for the provider to choose
/// from, and an id the endpoint lists only when asked. The branch must match
/// the connection too: a log that names no connection records the model of a
/// provider's connection, and a copy of one records what its source ran on,
/// which a connection of another provider would not serve.
pub(super) fn session_connection(
    settings: &AiSettings,
    session: Option<&Session>,
) -> Option<(String, Connection)> {
    let recorded = session
        .and_then(Session::current_connection)
        .filter(|name| settings.connections.contains_key(name));
    // A log that names no connection (one begun before connections were
    // recorded) still names the provider its model ran on: a connection of
    // that provider fits it, the one new sessions start on first.
    let by_provider = || {
        let provider = session.and_then(Session::current_model)?.provider;
        settings
            .default_connection()
            .filter(|name| settings.connections[*name].provider == provider)
            .or_else(|| {
                settings
                    .connections
                    .iter()
                    .find(|(_, c)| c.provider == provider)
                    .map(|(name, _)| name.as_str())
            })
            .map(str::to_string)
    };
    let name = recorded
        .or_else(by_provider)
        .or_else(|| settings.default_connection().map(str::to_string))?;
    let mut connection = settings.connections[&name].clone();
    if let Some(model) = session
        .and_then(Session::current_model)
        .filter(|model| !model.id.trim().is_empty())
        .filter(|model| model.provider == connection.provider)
    {
        connection.model = model.id;
        if let Some(window) = model.context_window {
            connection.context_window_fallback = Some(window);
        }
    }
    Some((name, connection))
}

/// A side call's provider when its connection names no model: the first
/// model the endpoint lists answers, as it does for a session. Asked once, on
/// the first call — side calls run on the agent's thread, never the UI's, so
/// the request may block there.
pub(super) struct FirstListedModel {
    pub(super) inner: Arc<dyn Provider>,
    pub(super) model: std::sync::OnceLock<Option<String>>,
}

impl Provider for FirstListedModel {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn stream(
        &self,
        request: &termide_agent_core::Request<'_>,
        on_event: &mut dyn FnMut(termide_agent_core::StreamEvent),
        cancel: &CancelToken,
    ) -> termide_agent_core::AssistantMessage {
        let listed = request
            .model
            .id
            .trim()
            .is_empty()
            .then(|| {
                self.model
                    .get_or_init(|| resolve_model(self.inner.as_ref(), ""))
                    .clone()
            })
            .flatten();
        let Some(id) = listed else {
            return self.inner.stream(request, on_event, cancel);
        };
        let model = ModelSpec {
            id,
            ..request.model.clone()
        };
        let request = termide_agent_core::Request {
            model: &model,
            system_prompt: request.system_prompt,
            messages: request.messages,
            tools: request.tools,
            thinking: request.thinking,
        };
        self.inner.stream(&request, on_event, cancel)
    }

    fn endpoint(&self) -> Option<String> {
        self.inner.endpoint()
    }

    fn list_models(&self) -> Result<Vec<termide_agent_core::ModelInfo>, String> {
        self.inner.list_models()
    }

    fn thinking_levels(&self, model: &str) -> Vec<ThinkingLevel> {
        self.inner.thinking_levels(model)
    }
}

/// The model a side call (`purpose` names it in warnings) runs on: the
/// connection `connection` names with `model` in place of its own when one is
/// given — a CLI agent's through its subscription, see [`AcpProvider`]; or,
/// with no connection named, the session's under `model`. A name that matches
/// no connection falls back to the session's model.
pub(super) fn side_model(
    settings: &AiSettings,
    choice: &termide_config::SideModel,
    purpose: &str,
) -> ModelChoice {
    let name = choice.connection.trim();
    let model = choice.model.trim();
    let session = || ModelChoice {
        own: None,
        session_model: (!model.is_empty()).then(|| model.to_string()),
    };
    match settings.connections.get(name) {
        _ if name.is_empty() => session(),
        Some(connection) if !termide_config::is_cli_provider(&connection.provider) => {
            let id = if model.is_empty() {
                connection.model.clone()
            } else {
                model.to_string()
            };
            let spec = ModelSpec {
                provider: "agent".to_string(),
                id: id.clone(),
                context_window: connection.effective_context_window(),
                max_tokens: None,
                thinking: ThinkingLevel::Off,
                reasoning_budget: None,
            };
            let mut provider = connection_provider(name, connection);
            if id.trim().is_empty() {
                provider = Arc::new(FirstListedModel {
                    inner: provider,
                    model: std::sync::OnceLock::new(),
                });
            }
            ModelChoice::own(provider, spec)
        }
        Some(connection) => match cli_acp_config(connection) {
            Some(config) => {
                let id = if model.is_empty() {
                    connection.model.trim().to_string()
                } else {
                    model.to_string()
                };
                let spec = ModelSpec {
                    provider: "agent".to_string(),
                    id,
                    context_window: 0,
                    max_tokens: None,
                    thinking: ThinkingLevel::Off,
                    reasoning_budget: None,
                };
                let cwd = std::env::current_dir().unwrap_or_default();
                let provider = AcpProvider::new(name, config, cwd);
                ModelChoice::own(Arc::new(provider), spec)
            }
            None => {
                log::warn!("{purpose} names {name:?}, which no side call can use");
                ModelChoice::default()
            }
        },
        None => {
            log::warn!("{purpose} names no model connection {name:?}; the session's model serves");
            ModelChoice::default()
        }
    }
}

/// The `auto` mode reviewer: the texts of `system/classify.md`, and the
/// model `[ai.auto_reviewer]` names, see [`side_model`]; with none named, on
/// a Claude Code or Codex connection the cheapest model its subscription
/// offers, see [`cheap_reviewer`].
pub(super) fn reviewer_setup(
    settings: &AiSettings,
    dirs: &AgentDirs,
    session: &str,
) -> ReviewerSetup {
    let choice = settings.reviewer_of(session);
    let model = cheap_reviewer(settings, &choice, session).unwrap_or_else(|| {
        side_model(
            settings,
            &choice,
            &format!("the reviewer of connection {session}"),
        )
    });
    ReviewerSetup {
        prompt: dirs.classify_prompt(),
        model,
        spent: termide_agent_core::SpentMeter::default(),
    }
}

/// The models the `/goal` judge and the `/handoff` brief of termide's own
/// loop run on: what `[ai.goal_judge]` and `[ai.handoff]` name, see
/// [`side_model`]; the session's own where they name none.
pub(super) fn side_models(settings: &AiSettings) -> SideModels {
    SideModels {
        goal_judge: side_model(settings, &settings.goal_judge, "[ai.goal_judge]"),
        handoff: side_model(settings, &settings.handoff, "[ai.handoff]"),
    }
}

/// The reviewer of a session on connection `session` when `choice` names no
/// model and that connection is Claude Code or Codex: the cheapest model of
/// the subscription, picked from those the agent offers — the session's own
/// model, often the frontier one, would spend the plan's limits on every
/// call reviewed. `None` elsewhere: the session's model reviews.
pub(super) fn cheap_reviewer(
    settings: &AiSettings,
    choice: &termide_config::SideModel,
    session: &str,
) -> Option<ModelChoice> {
    if !choice.connection.trim().is_empty() || !choice.model.trim().is_empty() {
        return None;
    }
    let connection = settings.connections.get(session)?;
    if !matches!(connection.provider.as_str(), "claude_code" | "codex") {
        return None;
    }
    let config = cli_acp_config(connection)?;
    let cwd = std::env::current_dir().unwrap_or_default();
    let spec = ModelSpec {
        provider: "agent".to_string(),
        id: String::new(),
        context_window: 0,
        max_tokens: None,
        thinking: ThinkingLevel::Off,
        reasoning_budget: None,
    };
    Some(ModelChoice::own(
        Arc::new(AcpProvider::new(session, config, cwd).cheapest()),
        spec,
    ))
}
