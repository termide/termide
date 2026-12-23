//! What an external (ACP) agent lets one choose: its models and settings as
//! it states them, the session's own picks until they are asked for, and
//! what the open picker offers. The panel asks the agent; this keeps the
//! answers. All of it is the running agent's: a new one starts with a new
//! [`AcpChoices`].

use termide_agent_core::{BackendModel, BackendOption};

/// A choice of the agent's: a setting's id, or the model's, and its value.
type Pick = (String, String);

#[derive(Debug, Default)]
pub(crate) struct AcpChoices {
    /// The settings to ask for once the agent's own are known: the session's
    /// picks ([`crate::Session::agent_options`]), else the model the
    /// configuration pre-selects for it.
    pending: Vec<Pick>,
    /// Whether the agent advertised any models (so a Model chip and picker
    /// are worth showing); latched once known.
    has_models: bool,
    /// The agent's settings as it last stated them, its model left out: what
    /// the Reasoning and Options chips show.
    options: Vec<BackendOption>,
    /// The models the open picker offers.
    offered_models: Vec<BackendModel>,
    /// The settings the open Options picker offers.
    offered_options: Vec<BackendOption>,
    /// The setting whose values the open picker offers.
    offered_values: Option<BackendOption>,
}

impl AcpChoices {
    /// Of an agent just started, to be asked for `pending`.
    pub(crate) fn new(pending: Vec<Pick>) -> Self {
        Self {
            pending,
            ..Self::default()
        }
    }

    pub(crate) fn has_models(&self) -> bool {
        self.has_models
    }

    /// The agent advertised models; whether that is news.
    pub(crate) fn note_models(&mut self) -> bool {
        !std::mem::replace(&mut self.has_models, true)
    }

    pub(crate) fn options(&self) -> &[BackendOption] {
        &self.options
    }

    /// Take the settings as the agent states them; whether they changed.
    pub(crate) fn set_options(&mut self, options: Vec<BackendOption>) -> bool {
        let changed = options != self.options;
        self.options = options;
        changed
    }

    /// The session's picks, once: when the agent has stated its models or
    /// settings and there are any to ask for.
    pub(crate) fn take_due(&mut self) -> Option<Vec<Pick>> {
        let stated = self.has_models || !self.options.is_empty();
        (stated && !self.pending.is_empty()).then(|| std::mem::take(&mut self.pending))
    }

    pub(crate) fn offer_models(&mut self, models: Vec<BackendModel>) {
        self.offered_models = models;
    }

    /// The model picked at `index`; the picker is closed.
    pub(crate) fn pick_model(&mut self, index: usize) -> Option<BackendModel> {
        std::mem::take(&mut self.offered_models)
            .into_iter()
            .nth(index)
    }

    pub(crate) fn offer_options(&mut self, options: Vec<BackendOption>) {
        self.offered_options = options;
    }

    /// The setting picked at `index`; the picker is closed.
    pub(crate) fn pick_option(&mut self, index: usize) -> Option<BackendOption> {
        std::mem::take(&mut self.offered_options)
            .into_iter()
            .nth(index)
    }

    pub(crate) fn offer_values(&mut self, option: BackendOption) {
        self.offered_values = Some(option);
    }

    /// Whether the open picker offers a setting's values.
    pub(crate) fn offers_values(&self) -> bool {
        self.offered_values.is_some()
    }

    /// The setting whose value was picked at `index`, with that value's id;
    /// the picker is closed.
    pub(crate) fn pick_value(&mut self, index: usize) -> Option<(BackendOption, String)> {
        let option = self.offered_values.take()?;
        let value = option.values.get(index)?.id.clone();
        Some((option, value))
    }
}
