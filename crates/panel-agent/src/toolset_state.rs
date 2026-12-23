//! What the session's model is offered and what of it is switched off: the
//! agent's own tools and skills, the MCP tools as they come and go, and how
//! far the model's context lags behind the user's choice. The panel talks to
//! the agent ([`crate::toolset`]); this keeps where things stand, and what
//! the guard refuses in step with it.

use std::collections::BTreeSet;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, RwLock};

use termide_agent_core::{LateTools, RwLockExt, Tool, ToolRegistry};

/// What the session switched off but the model still has in its context,
/// shared with the guard that refuses it.
pub(crate) type Blocked = Arc<RwLock<BTreeSet<String>>>;

/// How many refits set aside stay known until the agent reports one taken.
const STAGED_REFITS_KEPT: usize = 4;

/// What an agent's profile offers, for the checklist.
#[derive(Default)]
pub(crate) struct OfferedLists {
    pub(crate) tools: Vec<String>,
    pub(crate) skills: Vec<String>,
}

/// A refit handed to the agent, with what the panel takes on once the agent
/// reports it taken.
struct StagedRefit {
    id: u64,
    /// What the session had switched off when it was set aside.
    off: BTreeSet<String>,
    /// The agent's prompt as its definition gives it, without plan mode.
    system_prompt: String,
    tools: ToolRegistry,
}

/// MCP tools to hand to the worker once it is between runs.
pub(crate) struct Handover {
    pub(crate) arriving: Vec<Arc<dyn Tool>>,
    /// Those whose server replaced or withdrew them, by name.
    pub(crate) leaving: Vec<String>,
}

/// The session's tools and skills; see the module's description.
pub(crate) struct Toolset {
    /// What the session switched off: tool names and `skill:<name>`.
    off: BTreeSet<String>,
    /// What the running profile (its prompt and registry) was built without.
    /// Switched off but not in it means still in the model's context, so
    /// refused rather than gone.
    built_without: BTreeSet<String>,
    /// `off` less `built_without`: what the guard refuses.
    blocked: Blocked,
    /// Every tool and skill the agent offers.
    offer: OfferedLists,
    /// Tools still connecting.
    late: Option<Receiver<LateTools>>,
    /// Every MCP tool that arrived, with its server, switched off or not.
    arrived: Vec<(String, Arc<dyn Tool>)>,
    /// Those the worker does not have yet, and those it still has to lose.
    waiting: Vec<Arc<dyn Tool>>,
    leaving: Vec<String>,
    /// The prompt cache was lost, or a change came during a run: the next
    /// moment between runs rebuilds the context without what is refused.
    stale: bool,
    /// The refits handed to the agent and not yet reported taken, oldest
    /// first.
    staged: Vec<StagedRefit>,
    /// The number the last refit was handed over under.
    refit_seq: u64,
    /// Whether this panel is the one whose toolset checklist stands open.
    /// Only then does a tick ask the app to refresh it: with two agent panels
    /// open, the other one has nothing to say about this one's list. Every
    /// way of closing it, `Enter`, `Esc` and a heading button alike, comes
    /// back as `PanelCommand::ChecklistDone`.
    list_open: bool,
}

impl Toolset {
    /// The toolset of a session that switched `off` off. `rebuilt` when the
    /// profile it runs was built without that; otherwise the profile has
    /// everything.
    pub(crate) fn new(
        off: BTreeSet<String>,
        rebuilt: bool,
        offer: OfferedLists,
        late: Option<Receiver<LateTools>>,
    ) -> Self {
        let toolset = Self {
            built_without: if rebuilt {
                off.clone()
            } else {
                BTreeSet::new()
            },
            off,
            blocked: Blocked::default(),
            offer,
            late,
            arrived: Vec::new(),
            waiting: Vec::new(),
            leaving: Vec::new(),
            stale: false,
            staged: Vec::new(),
            refit_seq: 0,
            list_open: false,
        };
        toolset.sync_blocked();
        toolset
    }

    /// Refuse what is switched off but still in the model's context. Called
    /// by whatever changes either.
    fn sync_blocked(&self) {
        *self.blocked.write_ok() = self.off.difference(&self.built_without).cloned().collect();
    }

    /// The set the guard refuses, shared with it.
    pub(crate) fn blocked(&self) -> &Blocked {
        &self.blocked
    }

    pub(crate) fn off(&self) -> &BTreeSet<String> {
        &self.off
    }

    pub(crate) fn is_off(&self, key: &str) -> bool {
        self.off.contains(key)
    }

    /// What the running profile was built without.
    pub(crate) fn built_without(&self) -> &BTreeSet<String> {
        &self.built_without
    }

    pub(crate) fn in_context(&self, key: &str) -> bool {
        !self.built_without.contains(key)
    }

    /// Whether the context is not what the session chose: something switched
    /// off is still in it, or something switched on is not back yet.
    pub(crate) fn context_lags(&self) -> bool {
        self.off != self.built_without
    }

    pub(crate) fn offered_tools(&self) -> &[String] {
        &self.offer.tools
    }

    pub(crate) fn offered_skills(&self) -> &[String] {
        &self.offer.skills
    }

    /// The user's choice: `off` is switched off from here on.
    pub(crate) fn set_off(&mut self, off: BTreeSet<String>) {
        self.off = off;
        self.sync_blocked();
    }

    /// Switch `names` on. They are not in the context yet: they are arriving.
    /// `true` when any was switched off.
    pub(crate) fn switch_on<'a>(&mut self, names: impl Iterator<Item = &'a str>) -> bool {
        let mut changed = false;
        for name in names {
            changed |= self.off.remove(name);
            self.built_without.remove(name);
        }
        self.sync_blocked();
        changed
    }

    /// Another profile takes over: it offers its own lists, and its MCP tools
    /// come anew from `late`.
    pub(crate) fn take_profile(&mut self, offer: OfferedLists, late: Option<Receiver<LateTools>>) {
        self.offer = offer;
        self.late = late;
        self.arrived.clear();
        self.waiting.clear();
        self.leaving.clear();
    }

    /// Hear of MCP tools from `late`, keeping those that came.
    pub(crate) fn listen(&mut self, late: Option<Receiver<LateTools>>) {
        self.late = late;
    }

    /// A session that switched `off` off runs on a new worker, which has no
    /// refit set aside. `rebuilt` when its profile was built without `off`;
    /// otherwise the profile stays as it was.
    pub(crate) fn enter_session(&mut self, off: BTreeSet<String>, rebuilt: bool) {
        if rebuilt {
            self.built_without = off.clone();
        }
        self.set_off(off);
        self.staged.clear();
    }

    /// The running profile is now built without everything switched off.
    pub(crate) fn context_built(&mut self) {
        self.built_without = self.off.clone();
        self.sync_blocked();
    }

    /// The worker took a prompt and tools built afresh: the MCP tools that
    /// waited are among them, and nothing is left to rebuild.
    pub(crate) fn context_refreshed(&mut self) {
        self.waiting.clear();
        self.leaving.clear();
        self.stale = false;
        self.context_built();
    }

    /// The context is rebuilt at the next moment between runs.
    pub(crate) fn mark_stale(&mut self) {
        self.stale = true;
    }

    /// The prompt cache was lost: what is refused can leave the context
    /// almost for free once the run is between turns.
    pub(crate) fn cache_lost(&mut self) {
        if self.context_lags() {
            self.stale = true;
        }
    }

    pub(crate) fn is_stale(&self) -> bool {
        self.stale
    }

    /// Set aside a refit built without what is switched off now; the number
    /// to hand it over under.
    pub(crate) fn stage_refit(&mut self, system_prompt: String, tools: ToolRegistry) -> u64 {
        self.refit_seq += 1;
        // The agent may have taken an earlier one just before this replaced
        // it, so the few before stay known until one is reported taken.
        if self.staged.len() >= STAGED_REFITS_KEPT {
            self.staged.remove(0);
        }
        self.staged.push(StagedRefit {
            id: self.refit_seq,
            off: self.off.clone(),
            system_prompt,
            tools,
        });
        self.refit_seq
    }

    pub(crate) fn has_staged_refit(&self) -> bool {
        !self.staged.is_empty()
    }

    /// Forget the refits set aside; `true` when there were any.
    pub(crate) fn drop_refits(&mut self) -> bool {
        let any = self.has_staged_refit();
        self.staged.clear();
        any
    }

    /// The agent took refit `id`: the prompt and tools it runs on now. What
    /// was switched off with it has left the context.
    pub(crate) fn refit_taken(&mut self, id: u64) -> Option<(String, ToolRegistry)> {
        let at = self.staged.iter().position(|staged| staged.id == id)?;
        let taken = self.staged.remove(at);
        self.staged.retain(|other| other.id > id);
        // MCP tools that came or went after it was set aside are still to be
        // handed over; those it brought or dropped are done.
        self.waiting
            .retain(|tool| taken.tools.get(tool.name()).is_none());
        self.leaving.retain(|name| taken.tools.get(name).is_some());
        self.built_without = taken.off;
        if !self.context_lags() {
            self.stale = false;
        }
        self.sync_blocked();
        Some((taken.system_prompt, taken.tools))
    }

    /// Every MCP tool that arrived, with its server, switched off or not.
    pub(crate) fn arrived(&self) -> &[(String, Arc<dyn Tool>)] {
        &self.arrived
    }

    /// The names of the tools `server` brought.
    pub(crate) fn brought_by<'a>(&'a self, server: &'a str) -> impl Iterator<Item = &'a str> {
        self.arrived
            .iter()
            .filter(move |(source, _)| source == server)
            .map(|(_, tool)| tool.name())
    }

    /// What was heard of the MCP servers since the last call.
    pub(crate) fn poll_late(&mut self) -> Vec<LateTools> {
        let mut heard = Vec::new();
        while let Some(late) = &self.late {
            match late.try_recv() {
                Ok(event) => heard.push(event),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.late = None,
            }
        }
        heard
    }

    /// `source` brought `tools`. Every one is listed in the checklist; one
    /// switched off stays out of the registry, and so out of the context.
    pub(crate) fn arrive(&mut self, source: &str, tools: Vec<Arc<dyn Tool>>) {
        for tool in tools {
            self.arrived.push((source.to_string(), Arc::clone(&tool)));
            if self.off.contains(tool.name()) {
                self.built_without.insert(tool.name().to_string());
            } else {
                self.waiting.push(tool);
            }
        }
        self.sync_blocked();
    }

    /// Take `source`'s tools out of the checklist and the queue, and mark
    /// those the agent already has (`registry`) to leave it. `true` when the
    /// server had any.
    pub(crate) fn withdraw(&mut self, source: &str, registry: &ToolRegistry) -> bool {
        let mut names = Vec::new();
        self.arrived.retain(|(server, tool)| {
            if server == source {
                names.push(tool.name().to_string());
                return false;
            }
            true
        });
        self.waiting
            .retain(|tool| !names.iter().any(|name| name == tool.name()));
        for name in &names {
            self.built_without.remove(name);
            if registry.get(name).is_some() && !self.leaving.contains(name) {
                self.leaving.push(name.clone());
            }
        }
        self.sync_blocked();
        !names.is_empty()
    }

    /// Whether the worker has yet to be handed MCP tools that came or went.
    pub(crate) fn has_handover(&self) -> bool {
        !self.waiting.is_empty() || !self.leaving.is_empty()
    }

    pub(crate) fn take_handover(&mut self) -> Handover {
        Handover {
            arriving: std::mem::take(&mut self.waiting),
            leaving: std::mem::take(&mut self.leaving),
        }
    }

    /// The worker did not take `handover`: it waits for the next try.
    pub(crate) fn return_handover(&mut self, handover: Handover) {
        self.waiting = handover.arriving;
        self.leaving = handover.leaving;
    }

    pub(crate) fn set_list_open(&mut self, open: bool) {
        self.list_open = open;
    }

    pub(crate) fn is_list_open(&self) -> bool {
        self.list_open
    }
}

#[cfg(test)]
impl Toolset {
    pub(crate) fn offer_tools(&mut self, tools: &[&str]) {
        self.offer.tools = tools.iter().map(ToString::to_string).collect();
    }

    pub(crate) fn offer_skills(&mut self, skills: &[&str]) {
        self.offer.skills = skills.iter().map(ToString::to_string).collect();
    }

    pub(crate) fn switch_off(&mut self, names: &[&str]) {
        self.off.extend(names.iter().map(ToString::to_string));
        self.sync_blocked();
    }

    /// What the guard refuses now.
    pub(crate) fn refused(&self) -> BTreeSet<String> {
        self.blocked.read_ok().clone()
    }

    pub(crate) fn staged_refits(&self) -> usize {
        self.staged.len()
    }

    pub(crate) fn last_refit(&self) -> u64 {
        self.refit_seq
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(ToString::to_string).collect()
    }

    fn toolset(off: &[&str], rebuilt: bool) -> Toolset {
        Toolset::new(set(off), rebuilt, OfferedLists::default(), None)
    }

    #[test]
    fn what_is_refused_follows_the_choice_and_the_context() {
        assert_eq!(toolset(&["shell"], false).refused(), set(&["shell"]));
        let mut toolset = toolset(&["shell"], true);
        let guard = Arc::clone(toolset.blocked());
        assert!(guard.read_ok().is_empty(), "never in the context");

        toolset.set_off(set(&["shell", "read"]));
        assert_eq!(*guard.read_ok(), set(&["read"]));
        toolset.context_built();
        assert!(guard.read_ok().is_empty() && !toolset.context_lags());

        // A session that chose otherwise, on the profile as it was.
        toolset.enter_session(set(&["write"]), false);
        assert_eq!(*guard.read_ok(), set(&["write"]));
        assert!(!toolset.in_context("shell"));
        toolset.enter_session(set(&["write"]), true);
        assert!(guard.read_ok().is_empty());
        assert!(toolset.in_context("shell"));
    }

    #[test]
    fn a_refit_taken_leaves_the_later_ones_waiting() {
        let mut toolset = toolset(&["a"], false);
        let first = toolset.stage_refit("one".into(), ToolRegistry::new());
        toolset.set_off(set(&["a", "b"]));
        let second = toolset.stage_refit("two".into(), ToolRegistry::new());
        toolset.mark_stale();

        assert!(toolset.refit_taken(second + 1).is_none());
        assert_eq!(toolset.refit_taken(first).unwrap().0, "one");
        assert_eq!(toolset.refused(), set(&["b"]));
        assert!(toolset.is_stale() && toolset.has_staged_refit());
        assert_eq!(toolset.refit_taken(second).unwrap().0, "two");
        assert!(toolset.refused().is_empty());
        assert!(!toolset.is_stale() && !toolset.has_staged_refit());
    }

    #[test]
    fn only_the_last_refits_stay_known() {
        let mut toolset = toolset(&["a"], false);
        let first = toolset.stage_refit(String::new(), ToolRegistry::new());
        for _ in 0..STAGED_REFITS_KEPT {
            toolset.stage_refit(String::new(), ToolRegistry::new());
        }
        assert_eq!(toolset.staged_refits(), STAGED_REFITS_KEPT);
        assert!(toolset.refit_taken(first).is_none());
    }
}
