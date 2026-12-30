//! The agent definitions of a panel, their tools and their MCP servers.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use termide_agent_acp::AcpRuntime;
use termide_agent_core::{
    apply_tool_texts, build_system_prompt, discover_context_files, ensure_global_layout, AgentDirs,
    Mode, PromptOptions, RwLockExt, ToolRegistry, DEFAULT_AGENT, GLOBAL_AGENT_DIR,
};
use termide_agent_mcp::{Connections, TokenStore};
use termide_agent_recall::RecallTool;
use termide_agent_tools::{
    builtin_tools, JobsTool, QuestionTool, ShellTool, SkillTool, StartSession, StartSessionTool,
    SuggestCommandTool, SuggestGoalTool, SuggestLoopTool, TerminalsTool,
};
use termide_agent_web::{web_tools, Web};
use termide_panel_agent::{
    AgentCatalog, AgentEntry, AgentProfile, BackendFactory, HeldHook, Trusted,
};

use super::panel_tasks::PanelTasks;
use super::subagents::{SessionStarter, Subagents};
use super::{debug_tool, peers, terminals};

/// The OAuth sign-ins of MCP servers, under the configuration's agent
/// directory: live tokens, so the file is created readable by the user only.
const MCP_AUTH_FILE: &str = "mcp-auth.json";

/// The agent definitions of one panel: `agents/<name>/` across the agent
/// directories of the panel's working directory, the project and the
/// configuration, turned into prompts and tool sets.
pub(super) struct FsCatalog {
    cwd: PathBuf,
    project_root: PathBuf,
    pub(super) dirs: AgentDirs,
    /// The panel's MCP servers; connected once, shared by every agent.
    pub(super) mcp: Arc<Connections>,
    /// The project's approved launches: its servers and hooks start only
    /// once approved.
    pub(super) approvals: termide_agent_core::approvals::Approvals,
    /// Builds and runs a named agent as a subagent for the `start_session` tool;
    /// set once the provider and settings are known.
    pub(super) subagents: Option<Arc<Subagents>>,
    /// The web tools' service; set once the settings are known.
    pub(super) web: Option<Arc<Web>>,
    /// The project's `recall`; set once the settings are known.
    pub(super) recall: Option<Arc<RecallTool>>,
}

impl FsCatalog {
    pub(super) fn new(cwd: &Path, project_root: &Path) -> Self {
        let global_agent_dir = termide_config::get_config_dir()
            .ok()
            .map(|dir| dir.join(GLOBAL_AGENT_DIR));
        if let Some(global) = &global_agent_dir {
            if let Err(error) = ensure_global_layout(global) {
                log::warn!("cannot lay out {}: {error}", global.display());
            }
        }
        // Kept with termide's own data, where a repository cannot write.
        let approvals = termide_agent_core::approvals::Approvals::new(
            termide_project::approvals_path(project_root).ok(),
        );
        Self::with_global(
            cwd,
            project_root,
            global_agent_dir,
            dirs::home_dir().as_deref(),
            approvals,
        )
    }

    /// `home` is the user's home, whose `.agents/skills` join as the lowest
    /// skill level. A test passes `None` to be about the directories it made
    /// and nothing else: the skills a machine happens to keep at home would
    /// otherwise add a `skill` tool to every tool set it asserts on.
    pub(super) fn with_global(
        cwd: &Path,
        project_root: &Path,
        global_agent_dir: Option<PathBuf>,
        home: Option<&Path>,
        approvals: termide_agent_core::approvals::Approvals,
    ) -> Self {
        let dirs =
            AgentDirs::new(cwd, Some(project_root), global_agent_dir.as_deref()).with_home(home);
        let servers = mcp_servers(&dirs, &approvals);
        // OAuth sign-ins are the user's, kept beside the user's own agent
        // files rather than in any project.
        let mcp = match &global_agent_dir {
            Some(global) => {
                Connections::with_tokens(servers, TokenStore::new(global.join(MCP_AUTH_FILE)))
            }
            None => Connections::new(servers),
        };
        Self {
            cwd: cwd.to_path_buf(),
            project_root: project_root.to_path_buf(),
            mcp,
            approvals,
            dirs,
            subagents: None,
            web: None,
            recall: None,
        }
    }
}

impl AgentCatalog for FsCatalog {
    fn restart_delegate(
        &self,
        parent: u64,
        caller: &str,
        delegate: &termide_core::DelegateRestart,
        handed: termide_panel_agent::HandedDown,
    ) -> bool {
        self.subagents
            .as_ref()
            .is_some_and(|runner| runner.restart_background(parent, caller, delegate, handed))
    }

    fn set_mode(&self, mode: Mode) {
        if let Some(subagents) = &self.subagents {
            subagents.mode.set(mode);
        }
    }

    fn mcp_status(&self) -> Vec<termide_agent_core::McpServerState> {
        self.mcp.status()
    }

    fn mcp_reconnect(&self, server: &str) -> Result<termide_agent_core::McpReload, String> {
        self.mcp
            .reconnect(server, &mcp_servers(&self.dirs, &self.approvals))
    }

    /// The configuration is read from the files again, at every level, so
    /// an edit to any of them is what the reload applies.
    fn mcp_reload(&self) -> Option<termide_agent_core::McpReload> {
        Some(self.mcp.reload(mcp_servers(&self.dirs, &self.approvals)))
    }

    fn held_hooks(&self) -> Vec<HeldHook> {
        let (_, held) = self.approvals.split_hooks(self.dirs.hooks());
        held.into_iter()
            .map(|(name, hook)| HeldHook {
                launch: hook.launch_line(),
                fingerprint: hook.fingerprint(),
                name,
            })
            .collect()
    }

    /// A server is approved as it is configured now and connected; a hook
    /// as it is configured now, running from the next run on — each only
    /// while the file read now still holds the launch that was shown.
    fn trust(&self, name: &str, shown: &str) -> Result<Trusted, String> {
        if let Some(server) = self
            .dirs
            .mcp_servers()
            .get(name)
            .filter(|server| server.from_project)
        {
            if !self.approvals.approve_mcp(name, server, shown)? {
                return Ok(Trusted::Changed {
                    hook: false,
                    launch: server.launch_line(),
                    fingerprint: server.fingerprint(),
                });
            }
            let servers = mcp_servers(&self.dirs, &self.approvals);
            return self
                .mcp
                .reconnect(name, &servers)
                .map(|report| Trusted::Approved(Some(report)));
        }
        if let Some(hook) = self.dirs.hooks().get(name).filter(|hook| hook.from_project) {
            if !self.approvals.approve_hook(name, hook, shown)? {
                return Ok(Trusted::Changed {
                    hook: true,
                    launch: hook.launch_line(),
                    fingerprint: hook.fingerprint(),
                });
            }
            return Ok(Trusted::Approved(None));
        }
        Err(termide_i18n::t().agent_notice_trust_unknown_fmt(name))
    }

    fn mcp_login(&self, server: &str) -> Result<(), String> {
        self.mcp.login(server)
    }

    fn mcp_logout(&self, server: &str) -> Result<bool, String> {
        self.mcp.logout(server)
    }

    fn prompts(&self) -> Vec<termide_agent_core::PromptTemplate> {
        self.dirs.prompts()
    }

    fn commands(&self) -> Vec<termide_agent_core::CommandScript> {
        self.dirs.commands()
    }

    fn skills(&self) -> Vec<termide_agent_core::SkillInfo> {
        self.dirs.skills()
    }

    fn definition_problems(&self) -> Vec<termide_agent_core::DefinitionProblem> {
        self.dirs.definition_problems()
    }

    fn list(&self) -> Vec<AgentEntry> {
        self.dirs
            .agents()
            .into_iter()
            .map(|name| {
                // The default agent needs no definition, so unless one gives
                // it a description it is described by the panel's own label.
                let spec = self.dirs.spec(&name);
                let mut description = spec.description;
                if description.is_empty() && name == DEFAULT_AGENT {
                    description = termide_i18n::t().panel_agent().to_string();
                }
                AgentEntry {
                    name,
                    description,
                    icon: spec.icon,
                }
            })
            .collect()
    }

    /// The default agent always resolves; another name only when a root
    /// defines it.
    fn resolve(&self, name: &str) -> Option<AgentProfile> {
        self.resolve_without(name, &std::collections::BTreeSet::new())
    }

    /// The profile with what the session switched off left out of the
    /// registry and of the prompt: a tool by name, a skill as `skill:<name>`.
    fn resolve_without(
        &self,
        name: &str,
        off: &std::collections::BTreeSet<String>,
    ) -> Option<AgentProfile> {
        if name != DEFAULT_AGENT && !self.dirs.agents().iter().any(|n| n == name) {
            return None;
        }
        let definition = self.dirs.agent(name);
        // An external agent is offered the same tools as the built-in one,
        // as a CLI connection's agent is: its backend serves it those its
        // program takes in place of, or beside, its own (none at all to a
        // generic one).
        let backend: Option<BackendFactory> = definition.spec.acp.clone().map(|config| {
            let agent = name.to_string();
            Arc::new(move |setup: termide_agent_core::BackendSetup| {
                AcpRuntime::start(&agent, &config, setup)
                    .map(|runtime| Box::new(runtime) as Box<dyn termide_agent_core::Backend>)
            }) as BackendFactory
        });
        let mut tools = base_tools(&self.dirs, self.web.as_ref(), self.recall.as_ref(), true);
        // Someone watches the panel's agent to answer its questions, to
        // confirm a command it is offered and to start a goal or a loop it
        // offers. A subagent gets `question` alone, and only when its parent
        // has a user to answer it; headless mode builds its tools without them.
        tools.insert(Arc::new(QuestionTool));
        tools.insert(Arc::new(SuggestCommandTool));
        tools.insert(Arc::new(SuggestGoalTool));
        tools.insert(Arc::new(SuggestLoopTool));
        // The agents of the other panels are there to write to.
        for tool in peers::peer_tools(name, &self.project_root) {
            tools.insert(tool);
        }
        // The debugger, driven as the user drives it in the debug panel.
        tools.insert(debug_tool::debug_tool(&self.project_root));
        // `start_session` lets this agent hand work to the others or to a
        // copy of its session, and its `tools` list can leave it out like
        // any other capability; a lone agent delegates to a copy of itself.
        // Never for a subagent (no nesting: the subagent build path adds no
        // `start_session`).
        let start = SessionStarter {
            runner: self.subagents.clone(),
            project_root: self.project_root.clone(),
            caller: name.to_string(),
            external: backend.is_some(),
        };
        let start: StartSession = Arc::new(move |request, ctx, cancel, on_update| {
            start.start(request, ctx, cancel, on_update)
        });
        let delegates = if self.subagents.is_some() {
            self.delegatable()
        } else {
            Vec::new()
        };
        // Where each runs, for the model to pick by.
        let routing = self
            .subagents
            .as_ref()
            .map(|runner| {
                let settings = super::connections::applied_ai_settings(&runner.settings);
                let from = super::routing::Delegator::of(&runner.active.read_ok());
                super::routing::routing(&settings, &self.dirs, &from, &delegates)
            })
            .unwrap_or_default();
        tools.insert(Arc::new(StartSessionTool::with_routing(
            delegates, routing, start,
        )));
        // What the agent set going is its own to see and stop.
        tools.insert(Arc::new(JobsTool::new(Arc::new(PanelTasks))));
        // An external agent's `tools` list is ignored, with a warning.
        if backend.is_none() {
            restrict_tools(&mut tools, &definition.spec.tools, name);
        }
        // Skills are instructions, not a capability, so an agent's `tools`
        // list does not govern them: the tool comes with the skills.
        let all_skills = self.dirs.model_skills();
        let skill_names: Vec<String> = all_skills.iter().map(|skill| skill.name.clone()).collect();
        let skills: Vec<_> = all_skills
            .into_iter()
            .filter(|skill| !off.contains(&format!("skill:{}", skill.name)))
            .collect();
        if !skill_names.is_empty() {
            tools.insert(Arc::new(SkillTool::new(skills.clone())));
        }
        // What the session switched off leaves the registry here, before the
        // prompt lists the tools; a `skill` tool left with no skills goes too.
        let offered: Vec<String> = tools.iter().map(|tool| tool.name().to_string()).collect();
        for tool in off {
            tools.remove(tool);
        }
        if skills.is_empty() {
            tools.remove("skill");
        }
        // The user's `ai/tools/<name>.md` texts, before the prompt lists them.
        apply_tool_texts(&mut tools, &self.dirs.tool_texts());
        // The default agent's `AGENT.md` is the prompt template itself, not an
        // instruction file, so no global file joins the chain.
        let context_files = discover_context_files(&self.cwd, Some(&self.project_root), None);
        let mut options = PromptOptions::new(&self.cwd, &tools, &context_files);
        options.skills = &skills;
        options.soul = definition.soul.as_deref();
        Some(AgentProfile {
            system_prompt: build_system_prompt(&options),
            tools,
            model: definition.spec.model,
            mode: definition.spec.mode,
            // Subscribed with no servers too: a reload may bring some.
            late_tools: Some({
                // MCP servers and the project's plugins share the channel.
                let (tx, rx) = std::sync::mpsc::channel();
                self.mcp.subscribe_into(tx.clone());
                super::super::plugins::tool_hub().subscribe(&self.project_root, tx);
                rx
            }),
            backend,
            offered,
            skills: skill_names,
        })
    }
}

impl FsCatalog {
    /// The agents an agent can delegate to with the `start_session` tool: every
    /// agent, the default one, the caller itself and the external ones
    /// included.
    pub(super) fn delegatable(&self) -> Vec<(String, String)> {
        self.dirs
            .agents()
            .into_iter()
            // The caller itself too: a fresh copy of it, with a clean context,
            // is as good a delegate as any, and a lone agent can delegate.
            // External agents too: they run their own program for the task.
            .map(|name| {
                let description = self.dirs.spec(&name).description;
                (name, description)
            })
            .collect()
    }
}

/// The built-in tools followed by the web tools, before an agent's `tools`
/// list narrows them.
pub(super) fn base_tools(
    dirs: &AgentDirs,
    web: Option<&Arc<Web>>,
    recall: Option<&Arc<RecallTool>>,
    sessions: bool,
) -> ToolRegistry {
    let mut tools = builtin_tools(dirs.shims_dir());
    // The shell runs commands in terminal sessions too, which `terminals`
    // looks after; a run with no session to own them (headless) has neither.
    let terminals = sessions.then(|| {
        Arc::clone(terminals::agent_terminals()) as Arc<dyn termide_agent_core::TerminalSessions>
    });
    let shell = terminals::agent_terminals().shell();
    tools.insert(Arc::new(ShellTool {
        shell: if sessions {
            shell
        } else {
            shell.without_sessions()
        },
        shim_path: dirs.shims_dir(),
        terminals: terminals.clone(),
        ..ShellTool::default()
    }));
    if let Some(sessions) = terminals {
        tools.insert(Arc::new(TerminalsTool::new(sessions)));
    }
    for tool in web.map(web_tools).unwrap_or_default() {
        tools.insert(tool);
    }
    if let Some(recall) = recall {
        tools.insert(Arc::clone(recall) as Arc<dyn termide_agent_core::Tool>);
    }
    tools
}

/// Drop every tool not in `allowed`, warning about names that match none;
/// `None` keeps them all. Shared by the catalog and the subagent builder so
/// an agent's `tools` list means the same in both.
pub(super) fn restrict_tools(tools: &mut ToolRegistry, allowed: &Option<Vec<String>>, agent: &str) {
    let Some(allowed) = allowed else { return };
    for unknown in allowed.iter().filter(|name| tools.get(name).is_none()) {
        log::warn!("agent {agent}: no tool named {unknown}");
    }
    for tool in tools
        .names()
        .into_iter()
        .map(str::to_string)
        .collect::<Vec<_>>()
    {
        // `jobs` stops what `start_session` hands over, and `terminals`
        // closes what `shell` opens, so each comes with that tool.
        let opener = match tool.as_str() {
            "jobs" => Some("start_session"),
            "terminals" => Some("shell"),
            _ => None,
        };
        let comes_along = opener.is_some_and(|opener| allowed.iter().any(|name| name == opener));
        if !allowed.contains(&tool) && !comes_along {
            tools.remove(&tool);
        }
    }
}

/// The MCP servers of `dirs`, a project's held back unless approved as they
/// are configured now.
fn mcp_servers(
    dirs: &AgentDirs,
    approvals: &termide_agent_core::approvals::Approvals,
) -> std::collections::BTreeMap<String, termide_agent_core::McpServerConfig> {
    let mut servers = dirs.mcp_servers();
    approvals.withhold_mcp(&mut servers);
    servers
}
