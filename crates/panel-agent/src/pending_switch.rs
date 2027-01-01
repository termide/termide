//! Switches of model, connection and agent that are not made yet: picked
//! during a run and waiting for its next step or its end, or held by a card
//! asking the user about them. The panel makes the switches
//! ([`crate::pickers`]); this keeps which wait, and for what.

use termide_agent_core::ModelSpec;

/// A switch the user picked that loses the prompt cache, held while the
/// card asks whether to make it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CacheLoss {
    Model {
        id: String,
        window: Option<u64>,
    },
    /// An external agent's model, taken over ACP.
    AgentModel(String),
    /// `retry`: picked from a failure card, the request goes again there.
    Connection {
        name: String,
        retry: bool,
    },
    Agent(String),
}

/// A switch that restarts the session, which a run in flight cannot take
/// over: the card asking when holds it, and the run's next step boundary,
/// reached as a pause, or its end makes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RunSwitch {
    Connection(String),
    Agent(String),
}

/// See the module's description.
#[derive(Debug, Default)]
pub(crate) struct PendingSwitch {
    /// The model a run in flight still runs on while a model or reasoning
    /// level picked during it waits for the next step.
    running_model: Option<ModelSpec>,
    /// The connection it still runs on while one picked during it waits.
    running_connection: Option<String>,
    /// The agent it still runs as while one picked during it waits.
    running_agent: Option<String>,
    /// The number the last connection switch was handed over under.
    reconnect_seq: u64,
    /// A connection the session restarts on once the run in flight is over:
    /// one the loop cannot move to where it stands (a CLI agent's, or the
    /// built-in loop's from one).
    deferred_connection: Option<String>,
    /// An agent the session restarts as once the run in flight is over: an
    /// external one, or the built-in loop's from one.
    deferred_agent: Option<String>,
    /// The run was asked to pause to take a deferred switch at its next
    /// step: once the switch is made on the pause, the run carries on.
    resume_run: bool,
    /// The user was told the deferred switch waits for the tasks in the
    /// background.
    wait_told: bool,
    /// The switch the card asking when to make it is about.
    asked_when: Option<RunSwitch>,
    /// Set while a pick of the user's is applied: a switch that would lose
    /// the prompt cache asks first instead.
    picking: bool,
    /// The switch the card asking about the cache holds.
    cache_loss: Option<CacheLoss>,
    /// The connection picker open was raised from a failure card: the pick
    /// tries the failed request again on it.
    retry: bool,
    /// The connection's settings changed while a run was going on, to be
    /// taken when it is over: a turn is never switched to another endpoint
    /// mid-flight.
    refresh_due: bool,
}

/// Picks a run in flight takes at its next step.
impl PendingSwitch {
    /// `picked` is to replace `current`, the model last picked, at the run's
    /// next step. A pick back to the one the run is on leaves nothing
    /// waiting.
    pub(crate) fn queue_model(&mut self, current: &ModelSpec, picked: &ModelSpec) {
        let running = self.running_model.take().unwrap_or_else(|| current.clone());
        if running.id != picked.id || running.thinking != picked.thinking {
            self.running_model = Some(running);
        }
    }

    /// The model the run is still on while another waits for its next step.
    pub(crate) fn running_model(&self) -> Option<&ModelSpec> {
        self.running_model.as_ref()
    }

    pub(crate) fn model_taken(&mut self) {
        self.running_model = None;
    }

    /// The number to hand the next connection switch over under.
    pub(crate) fn next_reconnect(&mut self) -> u64 {
        self.reconnect_seq += 1;
        self.reconnect_seq
    }

    /// `picked` is to replace `left`, the connection last picked, at the
    /// run's next step; as with [`Self::queue_model`], not when the run is
    /// on it.
    pub(crate) fn queue_connection(&mut self, left: String, picked: &str) {
        let running = self.running_connection.take().unwrap_or(left);
        self.running_connection = (running != picked).then_some(running);
    }

    pub(crate) fn connection_waits(&self) -> bool {
        self.running_connection.is_some()
    }

    /// The run took the connection handed over under `id`; one picked since
    /// still waits.
    pub(crate) fn connection_taken(&mut self, id: u64) {
        if id == self.reconnect_seq {
            self.running_connection = None;
        }
    }

    /// Another agent is to replace `current`, the one last picked, at the
    /// run's next step.
    pub(crate) fn queue_agent(&mut self, current: &str) {
        self.running_agent
            .get_or_insert_with(|| current.to_string());
    }

    /// The agent the run is still running as while another waits.
    pub(crate) fn running_agent(&self) -> Option<&str> {
        self.running_agent.as_deref()
    }

    pub(crate) fn agent_taken(&mut self) {
        self.running_agent = None;
    }

    /// The run is over, or its session left: what it did not reach is the
    /// next run's from its start, and nothing waits any longer.
    pub(crate) fn run_over(&mut self) {
        self.running_model = None;
        self.running_connection = None;
        self.running_agent = None;
    }
}

/// Switches that restart the session once the run lets them.
impl PendingSwitch {
    /// The user is asked when to make `switch`.
    pub(crate) fn ask_when(&mut self, switch: RunSwitch) {
        self.asked_when = Some(switch);
    }

    /// The card asking when was answered: the switch it was about.
    pub(crate) fn take_asked_when(&mut self) -> Option<RunSwitch> {
        self.asked_when.take()
    }

    /// Leave `switch` for the end of the run, or the pause it was asked for.
    pub(crate) fn defer(&mut self, switch: RunSwitch) {
        self.wait_told = false;
        match switch {
            RunSwitch::Connection(name) => self.deferred_connection = Some(name),
            RunSwitch::Agent(name) => self.deferred_agent = Some(name),
        }
    }

    /// The deferred switch waits for the tasks in the background; `true` the
    /// first time, when the user is to be told.
    pub(crate) fn tell_wait(&mut self) -> bool {
        !std::mem::replace(&mut self.wait_told, true)
    }

    pub(crate) fn has_deferred(&self) -> bool {
        self.deferred_connection.is_some() || self.deferred_agent.is_some()
    }

    pub(crate) fn deferred_connection(&self) -> Option<&str> {
        self.deferred_connection.as_deref()
    }

    pub(crate) fn deferred_agent(&self) -> Option<&str> {
        self.deferred_agent.as_deref()
    }

    /// The connection left for the run's end, no longer waiting: it is
    /// switched to now, or another pick replaced it.
    pub(crate) fn take_deferred_connection(&mut self) -> Option<String> {
        self.deferred_connection.take()
    }

    /// As [`Self::take_deferred_connection`], for the agent.
    pub(crate) fn take_deferred_agent(&mut self) -> Option<String> {
        self.deferred_agent.take()
    }

    /// The run was asked to pause for a deferred switch, and is to carry on
    /// after it.
    pub(crate) fn resume_run_after(&mut self) {
        self.resume_run = true;
    }

    /// Whether the run's pause is only for a deferred switch.
    pub(crate) fn resumes_run(&self) -> bool {
        self.resume_run
    }

    /// The pause asked for a deferred switch is over; `true` when there was
    /// one.
    pub(crate) fn take_resume_run(&mut self) -> bool {
        std::mem::take(&mut self.resume_run)
    }

    /// Whether the pause asked for a switch has lost its reason: none is
    /// deferred any longer. Said once.
    pub(crate) fn drop_idle_pause(&mut self) -> bool {
        !self.has_deferred() && self.take_resume_run()
    }
}

/// What a switch asks the user first, and what it does after.
impl PendingSwitch {
    /// A pick of the user's is being applied, or (`false`) it was.
    pub(crate) fn set_picking(&mut self, picking: bool) {
        self.picking = picking;
    }

    /// Whether a switch that loses the prompt cache asks first.
    pub(crate) fn asks_first(&self) -> bool {
        self.picking
    }

    /// The user is asked whether to make `change`, which ends the pick.
    pub(crate) fn hold(&mut self, change: CacheLoss) {
        self.picking = false;
        self.cache_loss = Some(change);
    }

    /// Whether a switch is held by the card asking about the cache.
    pub(crate) fn is_held(&self) -> bool {
        self.cache_loss.is_some()
    }

    /// The card asking about the cache was answered: the switch it held.
    pub(crate) fn take_held(&mut self) -> Option<CacheLoss> {
        self.cache_loss.take()
    }

    /// Whether the connection picked next tries the failed request again.
    pub(crate) fn set_retry(&mut self, retry: bool) {
        self.retry = retry;
    }

    pub(crate) fn retries(&self) -> bool {
        self.retry
    }

    pub(crate) fn take_retry(&mut self) -> bool {
        std::mem::take(&mut self.retry)
    }

    /// The connection's settings are to be taken once the run is over.
    pub(crate) fn postpone_refresh(&mut self) {
        self.refresh_due = true;
    }

    pub(crate) fn is_refresh_due(&self) -> bool {
        self.refresh_due
    }

    /// The panel runs on its connection's current settings.
    pub(crate) fn refreshed(&mut self) {
        self.refresh_due = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connection_waits_until_the_last_pick_is_taken() {
        let mut switch = PendingSwitch::default();
        let first = switch.next_reconnect();
        switch.queue_connection("local".into(), "cloud");
        let second = switch.next_reconnect();
        switch.queue_connection("cloud".into(), "other");
        switch.connection_taken(first);
        assert!(switch.connection_waits());
        switch.connection_taken(second);
        assert!(!switch.connection_waits());

        // Back to the one the run never left.
        switch.queue_connection("local".into(), "cloud");
        switch.queue_connection("cloud".into(), "local");
        assert!(!switch.connection_waits());
    }

    #[test]
    fn the_agent_a_run_is_on_outlasts_later_picks() {
        let mut switch = PendingSwitch::default();
        switch.queue_agent("default");
        switch.queue_agent("review");
        assert_eq!(switch.running_agent(), Some("default"));
        switch.run_over();
        assert_eq!(switch.running_agent(), None);
    }

    #[test]
    fn a_pause_for_a_switch_stands_while_one_is_deferred() {
        let mut switch = PendingSwitch::default();
        switch.defer(RunSwitch::Connection("cli".into()));
        switch.defer(RunSwitch::Agent("review".into()));
        switch.resume_run_after();
        // The end of a run takes no deferred switch away.
        switch.run_over();
        switch.take_deferred_connection();
        assert!(!switch.drop_idle_pause() && switch.resumes_run());
        switch.take_deferred_agent();
        assert!(switch.drop_idle_pause() && !switch.drop_idle_pause());
    }
}
