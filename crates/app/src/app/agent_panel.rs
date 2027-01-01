//! Opening the coding agent panel: everything the panel needs is resolved
//! from configuration here, so the panel crate stays free of config and
//! filesystem policy.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use termide_agent_core::{
    AgentDirs, Decision, ForkSource, ModelSpec, PersistScope, Session, ShellOutput, ShellRunner,
    ThinkingLevel, Tool, ToolCall, ToolContext, DEFAULT_AGENT, GLOBAL_AGENT_DIR, SESSIONS_DIR,
};
use termide_agent_recall::{PanelDir, RecallSetup, RecallTool, RepoFinder, Solver, TimeLimits};
use termide_agent_tools::ShellTool;
use termide_config::AiSettings;
use termide_core::AgentSetupState;
use termide_panel_agent::{AgentCatalog, AgentPanel, AgentPanelSetup, FoldMode};

#[cfg(test)]
use {
    termide_agent_core::{
        now_secs, permission_channel, AgentEvent, AssistantMessage, Backend, CancelToken, Failure,
        FailureKind, LimitPolicy, Message, MessageOrigin, Mode, ModelChoice, OriginKind, Provider,
        Refusals, SessionParent, SessionSummary, Spender, StreamEvent, ToolUpdate, Usage,
        UserMessage,
    },
    termide_agent_mcp::Connections,
    termide_agent_providers::{ReasoningEcho, ReasoningParam},
    termide_agent_tools::{
        ForkedTask, JobsTool, OwnTasks, QuestionTool, SessionContext, SessionReply, SessionRequest,
        SessionShow, SkillTool, StartSession, StartSessionTool, SubagentOutcome, SubagentTask,
        SuggestCommandTool, SuggestGoalTool, SuggestLoopTool,
    },
    termide_agent_web::WebConfig,
    termide_config::Connection,
    termide_panel_agent::{ConnectionCatalog, ConnectionChoice, Trusted},
};

use super::App;

mod debug_tool;
pub(in crate::app) use debug_tool::Waiter as DebugWaiter;
mod headless;
pub(crate) mod live;
mod lsp_check;
pub(in crate::app) use lsp_check::LspChecks;
mod peers;
mod port;
mod snippets;
pub(in crate::app) use snippets::SnippetSources;
pub(crate) mod terminals;
pub use headless::{run_agent_headless, run_recall, HeadlessOutput};
pub(super) use peers::same_dir;
mod catalog;
mod cli_drive;
mod connections;
mod delegate;
mod delegate_log;
mod forks;
mod panel_tasks;
mod providers;
mod routing;
mod steps;
mod subagents;
mod task_runs;
mod web;
pub(crate) use connections::{publish_ai_settings, publish_shell};
pub(in crate::app) use forks::Handover;
pub(crate) use providers::{spawn_settings_model_fetch, SettingsModels};
pub(crate) use routing::take_routes_to_save;
pub(crate) use web::toggle_web_browser;
pub use web::web_browser_shown;

use catalog::{base_tools, restrict_tools, FsCatalog};
use connections::{
    resolve_model, reviewer_setup, session_connection, side_model, side_models, usable_connection,
    Active, ActiveSlot, AiConnections,
};
use forks::{fork_name, fork_source, fork_title, settle_fork, FORKED_RESULT};
use providers::{cli_acp_config, cli_provider_backend, connection_provider};
use subagents::{command_hooks, Subagents};
use web::shared_web;
#[cfg(test)]
use {
    cli_drive::{CliDrive, DETACH_POLL},
    connections::{cheap_reviewer, FirstListedModel, APPLIED_AI},
    delegate_log::{DelegateLog, DelegateRun},
    forks::{FORKED_REPORTING, FORK_TITLE_CHARS},
    panel_tasks::{background_report, PanelTasks},
    providers::{
        asks_for_prompt_cache, build_provider, codex_config, prefill_progress, reasoning_echo,
        reasoning_param,
    },
    steps::StepBudget,
    subagents::{
        run_error, subagent_mode, subagent_target, SessionStarter, SubagentReport, SubagentTarget,
        MAX_PARK_ATTEMPTS, SUBAGENT_MAX_TURNS,
    },
    task_runs::{let_go, park_or_answer},
};

impl App {
    /// Open a new agent panel. Like a new terminal, each call opens another
    /// one, so several agents can work in a project at once. Reports an
    /// error instead of opening when there is no connection to run on.
    pub(in crate::app) fn handle_open_agent(&mut self) -> Result<()> {
        // Like a new terminal, the agent works where the focused panel is
        // (a file manager's directory, an editor's file); the project root
        // when the panel has no directory of its own.
        let cwd = self
            .layout_manager
            .active_panel_mut()
            .and_then(|p| p.get_working_directory())
            .unwrap_or_else(|| self.state.project_root.clone());
        self.open_agent_in(cwd)
    }

    /// Open a new agent panel working in `cwd`, its banner listing the
    /// sessions filed for that directory.
    pub(in crate::app) fn open_agent_in(&mut self, cwd: PathBuf) -> Result<()> {
        let settings = self.state.config.ai.clone();
        if usable_connection(&settings).is_none() {
            let t = termide_i18n::t();
            self.show_error_modal(t.agent_not_configured().to_string());
            return Ok(());
        }
        let project_root = self.state.project_root.clone();
        let panel = AgentPanel::new(agent_setup(
            &settings,
            cwd,
            &project_root,
            DEFAULT_AGENT,
            None,
        ));
        self.add_panel(Box::new(panel));
        self.auto_save_layout();
        Ok(())
    }

    /// Fork an agent session: copy the log at `source` and open the copy in a
    /// new panel working in `cwd`. The panel that asked keeps its own session
    /// and is not touched, so both go on working the conversation apart, each
    /// writing its own log. The copy carries the agent and model its log
    /// recorded, as any reopened session does, and a name of its own so the
    /// two are told apart in the picker. With `focus`, the copy is compacted
    /// on it once it opens.
    pub(in crate::app) fn fork_agent_session(
        &mut self,
        source: &Path,
        cwd: &Path,
        focus: Option<String>,
    ) -> Result<()> {
        if let Err(error) = self.open_fork(source, cwd, focus, None, None) {
            self.show_error_modal(error);
        }
        Ok(())
    }

    /// Copy the log at `source` and open the copy in a new panel working in
    /// `cwd`, compacted on `focus` when given: the new session's id and its
    /// panel's number, or why it was not opened. `handover` is a fork the
    /// agent asked for with its `start_session` call: the copy, made in the middle of
    /// the run that call is part of, is brought to rest first — the call
    /// answered as the one that made the fork — and then takes the part of
    /// the work handed over as its first request.
    ///
    /// When the source runs on an external agent's session that the agent
    /// can branch, the copy runs on a branch of it rather than being told the
    /// conversation anew, so what the agent has cached of it serves the copy
    /// too. `opened` is dropped once the copy has its session, however it
    /// got one.
    pub(in crate::app) fn open_fork(
        &mut self,
        source: &Path,
        cwd: &Path,
        focus: Option<String>,
        handover: Option<Handover>,
        opened: Option<std::sync::mpsc::Sender<()>>,
    ) -> Result<(String, u64), String> {
        let t = termide_i18n::t();
        let source_session = Session::open(source).map_err(|error| {
            log::warn!("cannot open {}: {error}", source.display());
            t.agent_notice_cannot_fork_fmt(&error.to_string())
        })?;
        let name = fork_name(
            &source_session,
            handover.as_ref().map(|handover| handover.title.as_str()),
        );
        let copy = source_session.fork(cwd, name.as_deref()).map_err(|error| {
            log::warn!(
                "cannot fork the agent session {}: {error}",
                source.display()
            );
            t.agent_notice_cannot_fork_fmt(&error.to_string())
        })?;
        // What goes wrong from here leaves a copy no one has open, so it goes
        // back the way it came.
        let discard_copy = |error: String| {
            if let Err(error) = std::fs::remove_file(&copy) {
                log::warn!(
                    "cannot remove the unused session copy {}: {error}",
                    copy.display()
                );
            }
            error
        };
        let first = match handover {
            Some(Handover { call, first, .. }) => {
                settle_fork(&copy, &call, FORKED_RESULT)
                    .map_err(|error| discard_copy(t.agent_notice_cannot_fork_fmt(&error)))?;
                Some(first)
            }
            None => None,
        };
        let fork_from = fork_source(&source_session, cwd, opened);
        let settings = self.state.config.ai.clone();
        let Some(mut panel) = restore_numbered_agent_panel(
            &settings,
            &self.project_root,
            cwd.to_path_buf(),
            Some(copy.clone()),
            None,
            AgentSetupState::default(),
            None,
            fork_from,
        ) else {
            return Err(discard_copy(t.agent_not_configured().to_string()));
        };
        panel.start_fork(focus, first);
        let opened = (panel.session_id().unwrap_or_default(), panel.panel_id());
        self.add_panel(Box::new(panel));
        self.auto_save_layout();
        Ok(opened)
    }
}

/// Rebuild an agent panel saved in a project layout. `None` when there is
/// no connection to run on any more; a session log that has gone missing starts a
/// fresh session in the same project — on the `setup` saved for it when
/// nothing was sent in it —, an agent definition that has gone missing falls
/// back to the default one. `project_root` is the project the panel
/// belongs to, which may lie above `cwd`.
pub(crate) fn restore_agent_panel(
    settings: &AiSettings,
    project_root: &Path,
    cwd: PathBuf,
    session: Option<PathBuf>,
    agent: Option<String>,
    setup: AgentSetupState,
) -> Option<AgentPanel> {
    restore_numbered_agent_panel(
        settings,
        project_root,
        cwd,
        session,
        agent,
        setup,
        None,
        None,
    )
}

/// [`restore_agent_panel`] for a panel taking the place of the one numbered
/// `panel_id`, whose number it keeps; `None` gives it a number of its own.
/// `fork_from` is the agent's session a fork's copy branches off.
#[expect(
    clippy::too_many_arguments,
    reason = "the panel id and the fork source are independent overrides"
)]
fn restore_numbered_agent_panel(
    settings: &AiSettings,
    project_root: &Path,
    cwd: PathBuf,
    session: Option<PathBuf>,
    agent: Option<String>,
    setup: AgentSetupState,
    panel_id: Option<u64>,
    fork_from: Option<ForkSource>,
) -> Option<AgentPanel> {
    if usable_connection(settings).is_none() {
        log::warn!("agent panel not restored: no [ai.connections] entry to run on");
        return None;
    }
    // Exclusive: if this session is already open in another restored panel,
    // fall back to a fresh one rather than back two panels with one log. One
    // another termide holds — maybe running it right now, in a window that
    // is out of sight — is shown read-only, for the panel to take it up once
    // that termide lets it go.
    let session = session.and_then(|path| match Session::open_exclusive(&path) {
        Ok(session) => Some(session),
        Err(error) if Session::held_elsewhere(&path).is_some() => {
            log::info!(
                "agent session {} is held elsewhere: {error}",
                path.display()
            );
            Session::open_read_only(&path)
                .map_err(|error| log::warn!("cannot read {}: {error}", path.display()))
                .ok()
        }
        Err(error) => {
            log::warn!("cannot reopen agent session {}: {error}", path.display());
            None
        }
    });
    let agent = agent.as_deref().unwrap_or(DEFAULT_AGENT);
    let session = session.or_else(|| {
        seeded_session(
            settings,
            session_dir_of(&cwd).as_deref(),
            &cwd,
            agent,
            &setup,
        )
    });
    let mut panel_setup = agent_setup(settings, cwd, project_root, agent, session);
    panel_setup.panel_id = panel_id;
    panel_setup.fork_from = fork_from;
    Some(AgentPanel::new(panel_setup))
}

/// A fresh session log for `cwd` in `dir` that starts on `setup`: the saved
/// connection while it is still configured, with the model, reasoning level
/// and agent options picked on it. `None` when nothing was saved, so the
/// panel starts its session as a new one does.
fn seeded_session(
    settings: &AiSettings,
    dir: Option<&Path>,
    cwd: &Path,
    agent: &str,
    setup: &AgentSetupState,
) -> Option<Session> {
    if setup.is_empty() {
        return None;
    }
    // The model was picked on the saved connection: one that is gone takes
    // the default connection with its own model.
    let saved = setup
        .connection
        .as_ref()
        .and_then(|name| Some((name.clone(), settings.connections.get(name)?.clone())));
    let kept_model = saved.is_some();
    let (name, connection) = saved.or_else(|| session_connection(settings, None))?;
    let mut session = match Session::create_exclusive(dir?, cwd) {
        Ok(session) => session,
        Err(error) => {
            log::warn!("cannot start an agent session log: {error}");
            return None;
        }
    };
    // The order a new session records its setup in: the connection first,
    // the model after it is that connection's.
    let model = setup
        .model
        .as_deref()
        .filter(|_| kept_model)
        .unwrap_or(&connection.model);
    let written = session
        .append_connection_change(&name)
        .and_then(|_| session.append_model_change(&connection.provider, model, None))
        .and_then(|_| session.append_agent_change(agent))
        .and_then(
            |_| match setup.thinking.as_deref().and_then(ThinkingLevel::parse) {
                Some(level) => session.append_thinking_change(level).map(drop),
                None => Ok(()),
            },
        )
        .and_then(|_| {
            setup.options.iter().try_for_each(|(option, value)| {
                session.append_agent_option(option, value).map(drop)
            })
        });
    if let Err(error) = written {
        log::warn!("agent session write failed: {error}");
    }
    Some(session)
}

/// The `recall` tool of a project: its session logs, the repositories it
/// holds, the panel's directory at `cwd` when that lies outside it, and the
/// solver when `[ai.recall]` turns it on.
fn recall_tool(
    settings: &AiSettings,
    dirs: &AgentDirs,
    project_root: &Path,
    cwd: &Path,
) -> Arc<RecallTool> {
    let project_root =
        dunce::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    let panel_dir = dunce::canonicalize(cwd)
        .ok()
        .filter(|dir| !dir.starts_with(&project_root))
        .map(|dir| PanelDir {
            dir,
            sessions_dir: session_dir_of(cwd),
        });
    let solver = settings.recall.solver.then(|| Solver {
        prompt: dirs.recall_prompt(),
        model: side_model(
            settings,
            &termide_config::SideModel {
                connection: settings.recall.connection.clone(),
                model: settings.recall.model.clone(),
            },
            "[ai.recall]",
        ),
    });
    // 0 is no limit.
    let seconds = |secs: u64| (secs > 0).then(|| std::time::Duration::from_secs(secs));
    Arc::new(RecallTool::new(RecallSetup {
        sessions_dir: session_dir_of(&project_root),
        project_root,
        // Found at each search, on the agent's thread: a repository made
        // after the panel opened is searched too.
        find_repos: RepoFinder::new(termide_git::project_repos),
        panel_dir,
        solver,
        time_limits: TimeLimits {
            sessions: seconds(settings.recall.sessions_timeout_secs),
            git: seconds(settings.recall.git_timeout_secs),
            files: seconds(settings.recall.files_timeout_secs),
        },
    }))
}

/// Everything the panel needs, resolved from `settings` for a panel working
/// in `cwd` inside the termide project at `project_root` as the agent named
/// `agent`: the provider, the model, the tools, the system prompt and where
/// the session logs live.
fn agent_setup(
    settings: &AiSettings,
    cwd: PathBuf,
    project_root: &Path,
    agent: &str,
    session: Option<Session>,
) -> AgentPanelSetup {
    // Callers open a panel only with a connection to run on.
    let (connection_name, connection) =
        session_connection(settings, session.as_ref()).unwrap_or_default();
    let provider_kind = connection.provider.clone();
    let provider = connection_provider(&connection_name, &connection);
    terminals::agent_terminals().set_limit(settings.max_terminal_sessions);
    peers::set_hop_limit(settings.max_agent_messages);

    let mut catalog = FsCatalog::new(&cwd, project_root);
    let web = shared_web(&settings.web, &catalog.dirs);
    catalog.web = Some(Arc::clone(&web));
    let recall = recall_tool(settings, &catalog.dirs, project_root, &cwd);
    catalog.recall = Some(Arc::clone(&recall));
    // The subagent runner shares the provider, the rules and the model
    // defaults, so a delegated agent runs like the panel would run it.
    let active: ActiveSlot = Arc::new(std::sync::RwLock::new(Active {
        connection: connection_name.clone(),
        kind: provider_kind.clone(),
        provider: Arc::clone(&provider),
        model: connection.model.clone(),
        context_window: connection.effective_context_window(),
        reasoning_budget: connection.reasoning_budget(),
    }));
    let reviewer = reviewer_setup(settings, &catalog.dirs, &connection_name);
    let hooks = command_hooks(&catalog.dirs, &catalog.approvals, &cwd);
    catalog.subagents = Some(Arc::new(Subagents {
        hooks: hooks.clone(),
        active: Arc::clone(&active),
        settings: settings.clone(),
        dirs: catalog.dirs.clone(),
        web,
        recall,
        mcp: Arc::clone(&catalog.mcp),
        cwd: cwd.clone(),
        project_root: project_root.to_path_buf(),
        session_dir: session_dir_of(&cwd),
        rules: settings.permissions.clone(),
        mode: termide_agent_core::ModeHandle::new(settings.permissions.mode),
        max_tokens: settings.output_limit(),
        reasoning: settings.reasoning,
        compaction: settings.compaction,
        refusals: catalog.dirs.refusals(),
    }));
    let compaction_prompts = catalog.dirs.compaction_prompts();
    let plan_prompt = catalog.dirs.plan_prompt();
    let goal_prompt = catalog.dirs.goal_prompt();
    let handoff_prompt = catalog.dirs.handoff_prompt();
    let loop_prompt = catalog.dirs.loop_prompt();
    let refusals = catalog.dirs.refusals();
    let (agent, profile) = match catalog.resolve(agent) {
        Some(profile) => (agent.to_string(), profile),
        None => {
            log::warn!("no agent named {agent}; using {DEFAULT_AGENT}");
            let profile = catalog
                .resolve(DEFAULT_AGENT)
                .expect("the default agent always resolves");
            (DEFAULT_AGENT.to_string(), profile)
        }
    };
    let model = ModelSpec {
        provider: "agent".to_string(),
        id: profile.model.unwrap_or_else(|| connection.model.clone()),
        context_window: connection.effective_context_window(),
        max_tokens: settings.output_limit(),
        thinking: settings.reasoning,
        reasoning_budget: connection.reasoning_budget(),
    };
    let mut rules = settings.permissions.clone();
    if let Some(mode) = profile.mode {
        rules.mode = mode;
    }

    // A CLI-adapter provider (Claude Code, Codex, Gemini CLI) is an explicit choice of
    // backend, so it drives its own ACP adapter — over any `command` the agent
    // definition might carry. Otherwise the agent's own backend (if any) wins.
    let provider_backend = cli_provider_backend(&connection, &agent);
    let backend = provider_backend.clone().or(profile.backend);

    let session_dir = session_dir_of(&cwd);

    // Built before `cwd` moves into the setup: a hand-run command runs where
    // the panel works.
    let shell_run = user_shell_runner(&catalog.dirs, &cwd);
    // The reviewer of a connection switched to reads its texts from here.
    let connection_dirs = catalog.dirs.clone();

    AgentPanelSetup {
        panel_id: None,
        cwd,
        agent,
        catalog: Arc::new(catalog),
        late_tools: profile.late_tools,
        hooks,
        backend,
        provider_backend,
        connections: Some(Arc::new(AiConnections {
            settings: settings.clone(),
            dirs: connection_dirs,
            active,
        })),
        connection: connection_name,
        connection_settings: connection.clone(),
        provider,
        provider_kind,
        model,
        tools: profile.tools,
        rules,
        system_prompt: profile.system_prompt,
        compaction: settings.compaction,
        compaction_prompts,
        plan_prompt,
        goal_prompt,
        handoff_prompt,
        loop_prompt,
        reviewer,
        side_models: side_models(settings),
        refusals,
        fold: match settings.fold_blocks {
            termide_config::FoldBlocks::Immediately => FoldMode::Immediately,
            termide_config::FoldBlocks::OnFinish => FoldMode::OnFinish,
            termide_config::FoldBlocks::Never => FoldMode::Never,
        },
        persist_rule: Some({
            // The panel's own project, though another one is current when
            // the rule is granted.
            let project_root = project_root.to_path_buf();
            Arc::new(move |tool: &str, pattern: &str, decision, scope| {
                persist_rule(&project_root, tool, pattern, decision, scope)
            })
        }),
        session_dir,
        session,
        shell_run: Some(shell_run),
        terminals: Some(Arc::clone(terminals::agent_terminals()) as _),
        on_limit: settings.on_limit,
        fork_from: None,
    }
}

/// The runner behind `!` in the agent panel's input and `[Run]` on a
/// `suggest_command` card: the same `shell` tool the agent calls, so timeouts,
/// output cleaning and the full-log file behave identically either way. It is
/// built here rather than taken from the agent's registry because a command
/// the user ran is not governed by the tools an agent profile was given —
/// `restrict_tools` may well have left `shell` out of those.
/// Where the session logs of a panel working in `cwd` live: filed by that
/// directory, under the same `ai/` directory as the agents,
/// `<config>/ai/sessions/<path>/`.
pub(super) fn session_dir_of(cwd: &Path) -> Option<PathBuf> {
    termide_config::get_config_dir().ok().map(|dir| {
        dir.join(GLOBAL_AGENT_DIR)
            .join(SESSIONS_DIR)
            .join(termide_project::project_key(cwd))
    })
}

fn user_shell_runner(dirs: &AgentDirs, cwd: &Path) -> ShellRunner {
    let tool = ShellTool {
        shell: terminals::agent_terminals().shell(),
        shim_path: dirs.shims_dir(),
        ..ShellTool::default()
    };
    let cwd = cwd.to_path_buf();
    ShellRunner::new(move |command, cancel| {
        let call = ToolCall {
            id: "user-command".into(),
            name: "shell".into(),
            arguments: serde_json::json!({ "command": command }),
            extra_content: None,
        };
        // The user wrote the command, so there is no one to ask about it and
        // nothing for the reviewer to weigh; it runs in the panel's directory.
        let ctx = ToolContext::new(cwd.clone());
        let result = tool.execute(&call, &ctx, &mut |_| {}, cancel);
        Ok(ShellOutput {
            text: result.plain_text(),
            failed: result.is_error,
        })
    })
}

/// Persist an "allow always" rule as `[ai.permissions.<tool>]`: for the
/// project at `project_root`, in termide's data directory
/// (`termide_project::granted_rules_path`) — never in the repository, whose
/// config may not allow anything — or in the global configuration.
///
/// The rule is merged into the document rather than appended, so a repeated
/// grant updates it in place instead of writing a second `[ai.permissions.…]`
/// table (two tables of the same name are invalid TOML and would break the
/// whole file). `toml_edit` keeps the file's other settings, comments and
/// layout intact.
fn persist_rule(
    project_root: &Path,
    tool: &str,
    pattern: &str,
    decision: Decision,
    scope: PersistScope,
) {
    let path = match scope {
        // Not the project's own `.termide/config.toml`: the repository's
        // config may not allow anything, so the user's grants for it are
        // kept in termide's data instead.
        PersistScope::Project => match termide_project::granted_rules_path(project_root) {
            Ok(path) => path,
            Err(error) => {
                log::warn!("cannot find where to keep the project's rules: {error}");
                return;
            }
        },
        PersistScope::Global => match termide_config::Config::config_file_path() {
            Ok(path) => path,
            Err(error) => {
                log::warn!("cannot find the global configuration: {error}");
                return;
            }
        },
    };
    if let Some(dir) = path.parent() {
        if let Err(error) = std::fs::create_dir_all(dir) {
            log::warn!("cannot create {}: {error}", dir.display());
            return;
        }
    }
    if let Err(error) = merge_permission_rule(&path, tool, pattern, decision) {
        log::warn!(
            "cannot record the permission rule in {}: {error}",
            path.display()
        );
    }
}

/// Set `[ai.permissions.<tool>] <pattern> = <decision>` in the TOML document at
/// `path`, creating the file and the tables as needed. A file that does not
/// parse is left untouched (a hand-edit to fix) rather than appended to.
fn merge_permission_rule(path: &Path, tool: &str, pattern: &str, decision: Decision) -> Result<()> {
    use toml_edit::{value, DocumentMut, Item, Table};

    let value_str = match decision {
        Decision::Allow => "allow",
        Decision::Ask => "ask",
        Decision::Deny => "deny",
    };
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.into()),
    };
    let mut doc: DocumentMut = text.parse()?;

    // Walk to `ai.permissions.<tool>`, creating implicit tables on the way so
    // the sections merge with whatever the file already holds.
    let permissions = doc
        .entry("ai")
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_mut()
        .and_then(|ai| {
            ai.entry("permissions")
                .or_insert_with(|| Item::Table(Table::new()))
                .as_table_mut()
        })
        .ok_or_else(|| anyhow::anyhow!("[ai] or [ai.permissions] is not a table"))?;
    permissions.set_implicit(true);
    let table = permissions
        .entry(tool)
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_mut()
        .ok_or_else(|| anyhow::anyhow!("[ai.permissions.{tool}] is not a table"))?;
    table.insert(pattern, value(value_str));

    std::fs::write(path, doc.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests;
