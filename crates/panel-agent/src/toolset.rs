//! What the model has in its context: the session's tools, skills and MCP
//! tools the user can switch off, the guard that refuses those still in the
//! context, and the system prompt they share.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{mpsc, Arc, PoisonError, RwLock};

use termide_agent_core::{
    companion_tools, Hooks, LateTools, McpStatus, Mode, PromptError, Refit, SkillInfo, ToolCall,
    ToolContext, ToolDecision, ToolRegistry,
};
use termide_core::{ChecklistGroup, ChecklistItem, ChecklistRefresh, PanelEvent};

use crate::{AgentCatalog, AgentPanel, NoticeKind};

/// What the session switched off but the model still has in its context,
/// shared with the guard that refuses it.
pub(crate) type Blocked = Arc<RwLock<BTreeSet<String>>>;

/// The checklist of the session's tools, skills and MCP tools.
pub(crate) const TOOLSET_ACTION: &str = "agent_toolset";

/// How many refits set aside stay known until the agent reports one taken.
const STAGED_REFITS_KEPT: usize = 4;

/// A refit handed to the agent ([`AgentPanel::restage_refit`]), with what
/// the panel takes on once the agent reports it taken.
pub(crate) struct StagedRefit {
    id: u64,
    /// What the session had switched off when it was set aside.
    off: BTreeSet<String>,
    /// The agent's prompt as its definition gives it, without plan mode.
    system_prompt: String,
    tools: ToolRegistry,
}

/// The skills of `offered` the context holds (`off` names those it was built
/// without), as the catalog describes them: what an external agent on its
/// own prompt is told the `skill` tool loads.
pub(crate) fn served_skills(
    catalog: &dyn AgentCatalog,
    offered: &[String],
    off: &BTreeSet<String>,
) -> Vec<SkillInfo> {
    catalog
        .skills()
        .into_iter()
        .filter(|skill| offered.contains(&skill.name))
        .filter(|skill| !off.contains(&format!("skill:{}", skill.name)))
        .collect()
}

/// Refuses what the session switched off while it is still in the model's
/// context: a tool by its name, a skill by the name the `skill` tool loads.
pub(crate) struct ToolsetGuard {
    pub(crate) blocked: Blocked,
}

impl Hooks for ToolsetGuard {
    fn before_tool_call(&mut self, call: &ToolCall, _ctx: &ToolContext) -> ToolDecision {
        let blocked = self.blocked.read().unwrap_or_else(PoisonError::into_inner);
        let skill = (call.name == "skill")
            .then(|| call.arguments.get("name").and_then(|v| v.as_str()))
            .flatten()
            .map(|name| format!("skill:{name}"));
        if blocked.contains(&call.name) || skill.is_some_and(|key| blocked.contains(&key)) {
            return ToolDecision::Block {
                reason: "The user switched this off for the session; do not call it again."
                    .to_string(),
            };
        }
        ToolDecision::Allow
    }
}

impl AgentPanel {
    /// Whether the session has a toolset of termide's: the model calls
    /// termide's tools, the built-in loop's or those served to an external
    /// agent in place of its own, or it is served the tools of termide's MCP
    /// servers beside its own and some have come.
    pub(crate) fn has_toolset(&self) -> bool {
        self.runtime.capabilities().runs_host_tools
            || (self.runtime.capabilities().takes_mcp_tools && !self.mcp_arrived.is_empty())
    }

    /// Whether the toolset lists termide's built-in tools and skills, and not
    /// only its MCP servers' tools.
    fn toolset_lists_own(&self) -> bool {
        self.runtime.capabilities().runs_host_tools
    }

    /// Whether switching something off still takes it out of the context:
    /// before the first request, for an external agent too, which is started
    /// again on the new set (see [`Self::apply_toolset`]).
    fn toolset_fresh(&self) -> bool {
        self.is_fresh()
    }

    /// The system prompt as the agent receives it, written next to the
    /// session logs (or to the temp directory without them) so it can be
    /// opened in a viewer.
    pub(crate) fn write_system_prompt(&self) -> std::io::Result<PathBuf> {
        let dir = self.session_dir.clone().unwrap_or_else(std::env::temp_dir);
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("system-prompt.md");
        std::fs::write(&path, self.effective_system_prompt())?;
        Ok(path)
    }

    /// The tools an external agent on its own tools is served: termide's it
    /// has no counterpart of and the MCP servers' beside them, save those
    /// its context was built without.
    pub(crate) fn companions_served(&self) -> crate::ToolRegistry {
        let skills = served_skills(
            self.catalog.as_ref(),
            &self.offered_skills,
            &self.context_off,
        );
        let mut served = companion_tools(&self.tools, &skills);
        for name in &self.context_off {
            served.remove(name);
        }
        for (_, tool) in &self.mcp_arrived {
            if !self.context_off.contains(tool.name()) {
                served.insert(Arc::clone(tool));
            }
        }
        served
    }

    /// The prompt the worker runs on: the agent's, plus the plan-mode
    /// instructions while that mode is on.
    pub(crate) fn effective_system_prompt(&self) -> String {
        if self.mode.get() == Mode::Plan {
            self.runtime_config.plan_prompt.apply(&self.system_prompt)
        } else {
            self.system_prompt.clone()
        }
    }

    /// Hand the worker the current effective prompt. During a run the
    /// update is refused; it is retried when the run ends.
    pub(crate) fn sync_system_prompt(&mut self) {
        let prompt = self.effective_system_prompt();
        match self
            .runtime
            .update(Box::new(move |agent| agent.set_system_prompt(prompt)))
        {
            Ok(()) => self.prompt_stale = false,
            Err(PromptError::Busy) => self.prompt_stale = true,
            // An external agent has no prompt of ours to update.
            Err(_) => self.prompt_stale = false,
        }
        // A refit set aside must not bring the old prompt back.
        if !self.staged_refits.is_empty() {
            self.restage_refit();
        }
    }

    /// Refuse what is switched off but still in the model's context.
    pub(crate) fn sync_blocked(&self) {
        *self.blocked.write().unwrap_or_else(PoisonError::into_inner) = self
            .toolset_off
            .difference(&self.context_off)
            .cloned()
            .collect();
    }

    /// The agent's prompt, as its definition gives it, and its tools without
    /// what the session switched off.
    fn context_without_off(&self) -> Option<(String, ToolRegistry)> {
        let profile = self
            .catalog
            .resolve_without(&self.agent, &self.toolset_off)?;
        let mut tools = profile.tools;
        // The MCP tools that already arrived stay, save those switched off;
        // the profile's own subscription is not taken, so they do not arrive
        // (and announce themselves) twice.
        for (_, tool) in &self.mcp_arrived {
            if !self.toolset_off.contains(tool.name()) {
                tools.insert(Arc::clone(tool));
            }
        }
        Some((profile.system_prompt, tools))
    }

    /// `prompt` as the worker runs it: with the plan-mode instructions while
    /// that mode is on.
    fn worker_prompt(&self, prompt: &str) -> String {
        if self.mode.get() == Mode::Plan {
            self.runtime_config.plan_prompt.apply(prompt)
        } else {
            prompt.to_string()
        }
    }

    /// Rebuild the prompt and the registry without what the session switched
    /// off, so it leaves the model's context. Only worth it where the prompt
    /// cache is lost anyway (before the first request, after a compaction,
    /// on an agent or model switch): elsewhere it would cost the cache.
    /// During a run the agent takes it at its next compaction or model
    /// switch ([`Self::restage_refit`]), else when the run ends.
    pub(crate) fn refresh_context(&mut self) {
        if self.external {
            return;
        }
        if self.is_busy() {
            self.context_stale = true;
            self.restage_refit();
            return;
        }
        let Some((system_prompt, tools)) = self.context_without_off() else {
            return;
        };
        let prompt = self.worker_prompt(&system_prompt);
        let worker_tools = tools.clone();
        match self.runtime.update(Box::new(move |agent| {
            agent.set_system_prompt(prompt);
            *agent.tools_mut() = worker_tools;
        })) {
            Ok(()) => {
                self.system_prompt = system_prompt;
                self.tools = tools;
                self.waiting_tools.clear();
                self.leaving_tools.clear();
                self.context_off = self.toolset_off.clone();
                self.context_stale = false;
                self.running_agent = None;
                self.sync_blocked();
                self.withdraw_refit();
            }
            Err(PromptError::Busy) => {
                self.context_stale = true;
                self.restage_refit();
            }
            // A stopped worker takes no change; the panel keeps showing what
            // the agent really has, and the journal says why.
            Err(error) => log::warn!("The agent's tools and prompt were not updated: {error}"),
        }
    }

    /// Keep the agent's refit in step with what the session switched off:
    /// while something switched off is still in the context, the agent is
    /// handed the prompt and tools without it, to take where its prompt cache
    /// is lost anyway — a compaction, a switch to another model — in this run
    /// or a later one. Called wherever what it is built from changes.
    pub(crate) fn restage_refit(&mut self) {
        if self.external {
            return;
        }
        // An agent picked during the run is handed over whatever the
        // session switched off.
        if self.toolset_off == self.context_off && self.running_agent.is_none() {
            if !self.staged_refits.is_empty() {
                self.runtime.set_refit(None);
            }
            return;
        }
        let Some((system_prompt, tools)) = self.context_without_off() else {
            return;
        };
        self.refit_seq += 1;
        let id = self.refit_seq;
        self.runtime.set_refit(Some(Refit {
            id,
            system_prompt: self.worker_prompt(&system_prompt),
            tools: tools.clone(),
            now: self.running_agent.is_some(),
        }));
        // The agent may have taken an earlier one just before this replaced
        // it, so the few before stay known until one is reported taken.
        if self.staged_refits.len() >= STAGED_REFITS_KEPT {
            self.staged_refits.remove(0);
        }
        self.staged_refits.push(StagedRefit {
            id,
            off: self.toolset_off.clone(),
            system_prompt,
            tools,
        });
    }

    /// Withdraw the refit set aside: the agent has what it would bring.
    fn withdraw_refit(&mut self) {
        if !self.staged_refits.is_empty() {
            self.runtime.set_refit(None);
            self.staged_refits.clear();
        }
    }

    /// The agent took refit `id` ([`AgentEvent::Refitted`]): the panel now
    /// shows what it runs on, and what was switched off with it has left the
    /// context.
    pub(crate) fn refitted(&mut self, id: u64) {
        let Some(at) = self.staged_refits.iter().position(|staged| staged.id == id) else {
            return;
        };
        let staged = self.staged_refits.remove(at);
        self.staged_refits.retain(|other| other.id > id);
        // Each refit set aside since an agent was picked carries that agent.
        self.running_agent = None;
        // MCP tools that came or went after it was set aside are still to be
        // handed over; those it brought or dropped are done.
        self.waiting_tools
            .retain(|tool| staged.tools.get(tool.name()).is_none());
        self.leaving_tools
            .retain(|name| staged.tools.get(name).is_some());
        self.system_prompt = staged.system_prompt;
        self.tools = staged.tools;
        self.context_off = staged.off;
        if self.context_off == self.toolset_off {
            self.context_stale = false;
        }
        self.sync_blocked();
    }

    /// The checklist of what the session may use: the built-in tools, the
    /// skills, each MCP server's tools. Before the first request anything
    /// toggles freely; after it, what is in the context toggles between
    /// allowed and refused, and what is out of it is switched back on for the
    /// built-in loop to return where the prompt cache is lost anyway; an
    /// external agent's stays out until a new session.
    pub(crate) fn toolset_items(&self) -> Vec<ChecklistItem> {
        let t = termide_i18n::t();
        let fresh = self.toolset_fresh();
        let item = |key: String, label: String, group: String| {
            let off = self.toolset_off.contains(&key);
            let in_context = !self.context_off.contains(&key);
            let enabled = fresh || in_context || !self.external;
            let note = if !enabled {
                t.agent_toolset_note_new_session()
            } else if fresh {
                ""
            } else if !in_context && !off {
                t.agent_toolset_note_returning()
            } else if off && in_context {
                t.agent_toolset_note_refused()
            } else {
                ""
            };
            ChecklistItem {
                key,
                label,
                group,
                checked: !off,
                enabled,
                note: note.to_string(),
            }
        };
        let own = self.toolset_lists_own();
        let mut items: Vec<ChecklistItem> = self
            .offered_tools
            .iter()
            .filter(|_| own)
            // The skill loader goes with the skills, which have their own items.
            .filter(|name| name.as_str() != "skill")
            .map(|name| {
                item(
                    name.clone(),
                    name.clone(),
                    t.agent_toolset_builtin().to_string(),
                )
            })
            .collect();
        items.extend(self.offered_skills.iter().filter(|_| own).map(|name| {
            item(
                format!("skill:{name}"),
                name.clone(),
                t.agent_toolset_skills().to_string(),
            )
        }));
        items.extend(self.mcp_arrived.iter().map(|(server, tool)| {
            item(
                tool.name().to_string(),
                tool.name().to_string(),
                t.agent_toolset_mcp_fmt(server),
            )
        }));
        items
    }

    /// The hint line under the list's title: how it works, and — where there
    /// are MCP headings — what its buttons do.
    pub(crate) fn toolset_prompt(&self, groups: &[ChecklistGroup]) -> String {
        let t = termide_i18n::t();
        let mut prompt = t.agent_toolset_prompt().to_string();
        if !groups.is_empty() {
            prompt.push(' ');
            prompt.push_str(t.agent_toolset_buttons_hint());
        }
        prompt
    }

    /// Ask to bring the toolset checklist already open up to date. Cheap and
    /// quiet: the app drops it when no such list is open, so the panel may
    /// raise it on every tick that changed what the list shows.
    pub(crate) fn toolset_refresh(&self) -> PanelEvent {
        let groups = self.toolset_groups();
        let prompt = Some(self.toolset_prompt(&groups));
        PanelEvent::RefreshChecklist(ChecklistRefresh {
            action: TOOLSET_ACTION.to_string(),
            prompt,
            items: self.toolset_items(),
            groups,
        })
    }

    /// Apply the checklist: what is left unchecked is switched off. Before
    /// the first request that takes it out of the context at once; later it
    /// is refused until a compaction takes it out.
    pub(crate) fn apply_toolset(&mut self, checked: &[String]) {
        let fresh = self.toolset_fresh();
        let before = self.toolset_off.clone();
        let mut off = self.toolset_off.clone();
        for item in self.toolset_items() {
            if !item.enabled {
                continue;
            }
            if checked.contains(&item.key) {
                off.remove(&item.key);
            } else {
                off.insert(item.key);
            }
        }
        if off == self.toolset_off {
            return;
        }
        self.toolset_off = off;
        if let Some(session) = &mut self.session {
            let disabled: Vec<String> = self.toolset_off.iter().cloned().collect();
            if let Err(error) = session.append_toolset(&disabled) {
                log::warn!("agent session write failed: {error}");
            }
        }
        if fresh && self.external {
            // An external agent took its tools and its prompt when its
            // session opened, before any request: with nothing asked yet,
            // starting it again on the new set costs only the start.
            self.rebuild_keeping_prompt();
        } else if fresh {
            self.refresh_context();
        } else {
            self.sync_blocked();
            self.restage_refit();
        }
        self.announce_toolset(&before);
    }

    /// Take `names` off what the session switched off, the change written
    /// to the session. They are not in the context yet: they are arriving.
    fn switch_on<'a>(&mut self, names: impl Iterator<Item = &'a str>) {
        let mut changed = false;
        for name in names {
            changed |= self.toolset_off.remove(name);
            self.context_off.remove(name);
        }
        if !changed {
            return;
        }
        if let Some(session) = &mut self.session {
            let disabled: Vec<String> = self.toolset_off.iter().cloned().collect();
            if let Err(error) = session.append_toolset(&disabled) {
                log::warn!("agent session write failed: {error}");
            }
        }
    }

    /// Say what a change of the toolset did. A server whose tools changed
    /// gets its line — rewritten in place under the banner, a new one in a
    /// conversation, since from here on the model has a different set; the
    /// built-in tools and skills get one line between them in a
    /// conversation, and the banner's `tools` count before it.
    fn announce_toolset(&mut self, before: &BTreeSet<String>) {
        let changed: BTreeSet<&String> = before.symmetric_difference(&self.toolset_off).collect();
        let mut servers: Vec<String> = Vec::new();
        for (server, tool) in &self.mcp_arrived {
            if changed.contains(&tool.name().to_string()) && !servers.contains(server) {
                servers.push(server.clone());
            }
        }
        for server in servers {
            let line = self.mcp_tools_line(&server);
            self.mcp_notice(&server, line, NoticeKind::Info);
        }
        if self.banner_shown() {
            return;
        }
        let is_mcp = |key: &str| self.mcp_arrived.iter().any(|(_, tool)| tool.name() == key);
        let shown = |keys: Vec<&String>| -> String {
            let names: Vec<&str> = keys
                .into_iter()
                .map(|key| key.strip_prefix("skill:").unwrap_or(key))
                .collect();
            if names.is_empty() {
                "—".to_string()
            } else {
                names.join(", ")
            }
        };
        let off: Vec<&String> = self
            .toolset_off
            .difference(before)
            .filter(|key| !is_mcp(key))
            .collect();
        let on: Vec<&String> = before
            .difference(&self.toolset_off)
            .filter(|key| !is_mcp(key))
            .collect();
        if off.is_empty() && on.is_empty() {
            return;
        }
        let text = termide_i18n::t().agent_notice_toolset_changed_fmt(&shown(off), &shown(on));
        self.notice(text, NoticeKind::Info);
    }

    /// `(on, all)` of the tools `server` brought.
    pub(crate) fn mcp_tool_count(&self, server: &str) -> (usize, usize) {
        let tools: Vec<&str> = self
            .mcp_arrived
            .iter()
            .filter(|(s, _)| s == server)
            .map(|(_, tool)| tool.name())
            .collect();
        let off = tools
            .iter()
            .filter(|name| self.toolset_off.contains(**name))
            .count();
        (tools.len() - off, tools.len())
    }

    /// A connected server's line: its tools, and how many are on when not all.
    pub(crate) fn mcp_tools_line(&self, server: &str) -> String {
        let t = termide_i18n::t();
        match self.mcp_tool_count(server) {
            (on, all) if on == all => t.agent_notice_mcp_connected_fmt(server, all),
            (on, all) => t.agent_notice_mcp_tools_on_fmt(server, on, all),
        }
    }

    /// A line about the MCP server `server`. Under the banner a server has
    /// one, rewritten in place as it changes, since there it is the state of
    /// things and not a history; in a conversation every change is a line of
    /// its own.
    pub(crate) fn mcp_notice(&mut self, server: &str, text: String, kind: NoticeKind) {
        let text = plugin_notice(server, text);
        if self.banner_shown() {
            if let Some(&index) = self.mcp_lines.get(server) {
                if self.transcript.replace_notice(index, text.clone(), kind) {
                    return;
                }
            }
            self.mcp_lines
                .insert(server.to_string(), self.transcript.items().len());
        }
        self.notice(text, kind);
    }

    /// `on/all` of what the session offers, for the banner and the chip:
    /// the checklist's items and how many of them are checked. What the
    /// session switched off but is not offered now — the tools of an MCP
    /// server that has not connected, or no longer exists — counts neither
    /// way.
    pub(crate) fn toolset_counts(&self) -> (usize, usize) {
        let items = self.toolset_items();
        let on = items.iter().filter(|item| item.checked).count();
        (on, items.len())
    }

    /// Take in tools that finished connecting and hand them to the worker as
    /// soon as it is between runs. `true` when something was shown.
    pub(crate) fn poll_late_tools(&mut self) -> bool {
        let mut arrivals = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = &self.late_tools {
            loop {
                match rx.try_recv() {
                    Ok(event) => arrivals.push(event),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        if disconnected {
            self.late_tools = None;
        }
        let changed = !arrivals.is_empty();
        let t = termide_i18n::t();
        for event in arrivals {
            // Every event but a sign-in under way speaks for all the server's
            // tools: what it had before goes, and a `Ready` brings the new set.
            let replaced = !matches!(event, LateTools::LoginStarted { .. })
                && self.withdraw_mcp_source(event.source());
            match event {
                LateTools::Ready { source, tools } => {
                    let asked = self.mcp_reconnecting.remove(&source);
                    let text = if asked {
                        t.agent_notice_mcp_reconnected_fmt(&source, tools.len())
                    } else if replaced {
                        t.agent_notice_mcp_updated_fmt(&source, tools.len())
                    } else {
                        t.agent_notice_mcp_connected_fmt(&source, tools.len())
                    };
                    // A server ticked on in the list brings its tools on.
                    if self.mcp_enable.remove(&source) {
                        self.switch_on(tools.iter().map(|tool| tool.name()));
                    }
                    // Every one is listed in the checklist; one switched off
                    // stays out of the registry, and so out of the context.
                    for tool in tools {
                        let name = tool.name().to_string();
                        self.mcp_arrived.push((source.clone(), Arc::clone(&tool)));
                        if self.toolset_off.contains(&name) {
                            self.context_off.insert(name);
                        } else {
                            self.waiting_tools.push(tool);
                        }
                    }
                    self.sync_blocked();
                    // Under the banner the line says where the server stands
                    // now, switched-off tools counted; later it says what
                    // happened.
                    let text = if self.banner_shown() {
                        self.mcp_tools_line(&source)
                    } else {
                        text
                    };
                    self.mcp_notice(&source, text, NoticeKind::Info);
                }
                LateTools::Failed { source, error } => {
                    self.mcp_reconnecting.remove(&source);
                    let text = t.agent_notice_mcp_error_fmt(&source, &error);
                    self.mcp_notice(&source, text, NoticeKind::Warn);
                }
                LateTools::Gone { source } => {
                    self.mcp_reconnecting.remove(&source);
                    let text = t.agent_notice_mcp_gone_fmt(&source);
                    self.mcp_notice(&source, text, NoticeKind::Info);
                }
                LateTools::NeedsLogin { source } => {
                    self.mcp_reconnecting.remove(&source);
                    let text = t.agent_notice_mcp_needs_login_fmt(&source);
                    self.mcp_notice(&source, text, NoticeKind::Warn);
                }
                LateTools::LoginStarted { source, url } => {
                    let text = t.agent_notice_mcp_login_started_fmt(&source, &url);
                    self.mcp_notice(&source, text, NoticeKind::Info);
                }
                LateTools::NeedsApproval {
                    source,
                    launch,
                    fingerprint,
                } => {
                    self.mcp_reconnecting.remove(&source);
                    let text = t.agent_notice_mcp_needs_approval_fmt(&source, &launch);
                    self.shown_launches.insert(source.clone(), fingerprint);
                    self.mcp_notice(&source, text, NoticeKind::Warn);
                }
            }
        }
        let pending = !self.waiting_tools.is_empty() || !self.leaving_tools.is_empty();
        if pending && !self.is_busy() {
            let batch = std::mem::take(&mut self.waiting_tools);
            let leaving = std::mem::take(&mut self.leaving_tools);
            let handed = if self.external && self.runtime.capabilities().runs_host_tools {
                // One on termide's tools is served the whole set anew.
                let mut served = self.tools.clone();
                for name in &leaving {
                    served.remove(name);
                }
                for tool in &batch {
                    served.insert(Arc::clone(tool));
                }
                self.runtime.update_host_tools(served)
            } else if self.external && self.runtime.capabilities().takes_mcp_tools {
                self.runtime.update_host_tools(self.companions_served())
            } else if self.external {
                // One on its own tools alone takes none of ours.
                Err(PromptError::Unsupported)
            } else {
                let (for_worker, leaving_worker) = (batch.clone(), leaving.clone());
                self.runtime.update(Box::new(move |agent| {
                    for name in &leaving_worker {
                        agent.tools_mut().remove(name);
                    }
                    for tool in for_worker {
                        agent.tools_mut().insert(tool);
                    }
                }))
            };
            match handed {
                Ok(()) => {
                    for name in &leaving {
                        self.tools.remove(name);
                    }
                    for tool in batch {
                        self.tools.insert(tool);
                    }
                }
                Err(_) => {
                    self.waiting_tools = batch;
                    self.leaving_tools = leaving;
                }
            }
        }
        // The refit set aside brings the tools as they now stand.
        if changed && (self.toolset_off != self.context_off || !self.staged_refits.is_empty()) {
            self.restage_refit();
        }
        self.tell_mcp_settled();
        changed
    }

    /// Tell an external agent served the MCP servers' tools beside its own
    /// that they have all answered and theirs are handed over, so it opens its
    /// session with them: it lists them once. A server that connected counts
    /// once its tools are here, not only reported.
    fn tell_mcp_settled(&mut self) {
        if self.mcp_settled_told
            || !self.external
            || !self.waiting_tools.is_empty()
            || !self.leaving_tools.is_empty()
            || !self.runtime.capabilities().takes_mcp_tools
        {
            return;
        }
        let settled = self
            .catalog
            .mcp_status()
            .iter()
            .all(|server| match server.status {
                McpStatus::Connecting => false,
                McpStatus::Ready { tools } => {
                    self.mcp_arrived
                        .iter()
                        .filter(|(source, _)| *source == server.name)
                        .count()
                        >= tools
                }
                _ => true,
            });
        if settled {
            self.runtime.host_tools_settled();
            self.mcp_settled_told = true;
        }
    }

    /// Take `source`'s MCP tools out of the checklist and the queue, and mark
    /// those the agent already has to leave its registry. `true` when the
    /// server had any.
    fn withdraw_mcp_source(&mut self, source: &str) -> bool {
        let mut names = Vec::new();
        self.mcp_arrived.retain(|(server, tool)| {
            if server == source {
                names.push(tool.name().to_string());
                return false;
            }
            true
        });
        self.waiting_tools
            .retain(|tool| !names.iter().any(|name| name == tool.name()));
        for name in &names {
            self.context_off.remove(name);
            if self.tools.get(name).is_some() && !self.leaving_tools.contains(name) {
                self.leaving_tools.push(name.clone());
            }
        }
        !names.is_empty()
    }
}

/// A notice about a source of tools names it `mcp <source>` in every
/// language; a plugin's reads `plugin <name>` instead.
fn plugin_notice(source: &str, text: String) -> String {
    let Some(name) = source.strip_prefix(termide_agent_core::PLUGIN_TOOL_SOURCE) else {
        return text;
    };
    match text.strip_prefix(&format!("mcp {source}")) {
        Some(rest) => format!("plugin {name}{rest}"),
        None => text,
    }
}

#[cfg(test)]
mod plugin_notice_tests {
    use super::plugin_notice;

    #[test]
    fn a_plugin_is_named_as_one() {
        assert_eq!(
            plugin_notice("plugin:fmt", "mcp plugin:fmt: 2 tools connected".into()),
            "plugin fmt: 2 tools connected"
        );
        assert_eq!(
            plugin_notice("github", "mcp github: 2 tools connected".into()),
            "mcp github: 2 tools connected"
        );
    }
}
