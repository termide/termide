//! The AI tab's connections: the rows that list them and the page that edits
//! one. The page edits the connection in place in the config, so the modal's
//! own Apply and Cancel cover it like every other field.

use std::collections::BTreeSet;

use termide_config::{Connection, SideModel};
use termide_core::model_label::model_labels;
use termide_core::SecretText;
use termide_i18n as i18n;

use super::fields::{
    bool_str, empty_or, provider_label, step_value, ContentRow, EnumOptions, FieldDescriptor,
    FieldType, MODEL_TYPE_SENTINEL, PROVIDER_VALUES,
};
use super::page::PageKind;
use super::{ApiKeyChange, SettingsModal, SettingsTab};

/// The connection page's fields, as indices into [`connection_fields`].
pub(super) const NAME: usize = 0;
pub(super) const PROVIDER: usize = 1;
pub(super) const BASE_URL: usize = 2;
pub(super) const API_KEY_ENV: usize = 3;
pub(super) const MODEL: usize = 4;
pub(super) const CONTEXT_WINDOW: usize = 5;
pub(super) const DEFAULT: usize = 6;
pub(super) const SUBAGENTS: usize = 7;
pub(super) const MAX_REQUESTS: usize = 8;
pub(super) const REVIEWER: usize = 9;
pub(super) const CONTEXT_LIMIT: usize = 10;
/// The key kept in the password vault: a dropdown of what can be done
/// with it, never its value.
pub(super) const API_KEY: usize = 11;
/// Whether to identify termide to the endpoint. On the page only for an
/// endpoint that files usage by app, where the switch means something.
pub(super) const APP_ATTRIBUTION: usize = 12;
/// How many tokens one call may spend reasoning; 0 for no bound.
pub(super) const REASONING_BUDGET: usize = 13;
/// A CLI agent's reasoning level for new sessions: a dropdown of the levels
/// the agent offers for the chosen model.
pub(super) const REASONING: usize = 14;
/// The model of the subagents' connection, in place of its own.
pub(super) const SUBAGENTS_MODEL: usize = 15;
/// The model of the reviewer's connection, in place of its own.
pub(super) const REVIEWER_MODEL: usize = 16;

/// Whether a connection page field chooses a model, including the models of
/// a subagent's or reviewer's connection rather than the open connection's.
pub(super) fn is_model_field(index: usize) -> bool {
    matches!(index, MODEL | SUBAGENTS_MODEL | REVIEWER_MODEL)
}

/// The API key dropdown's entries besides the current state, stored as an
/// empty value.
pub(super) const API_KEY_ENTER: &str = "\u{0}api-key-enter";
pub(super) const API_KEY_REMOVE: &str = "\u{0}api-key-remove";
pub(super) const API_KEY_MOVE_ENV: &str = "\u{0}api-key-move-env";

/// The fields of the connection page.
pub(super) fn connection_fields() -> Vec<FieldDescriptor> {
    let t = i18n::t();
    vec![
        FieldDescriptor {
            label: t.settings_ai_connection_name(),
            field_type: FieldType::OptionalText,
        },
        FieldDescriptor {
            label: t.settings_agent_provider(),
            field_type: FieldType::Enum,
        },
        FieldDescriptor {
            label: t.settings_agent_base_url(),
            field_type: FieldType::OptionalText,
        },
        FieldDescriptor {
            label: t.settings_agent_api_key_env(),
            field_type: FieldType::OptionalText,
        },
        FieldDescriptor {
            // A dropdown: the endpoint's models when the app has fetched
            // them (with a "type an id" escape), just the escape otherwise.
            label: t.settings_agent_model(),
            field_type: FieldType::Enum,
        },
        FieldDescriptor {
            label: t.settings_agent_context_window(),
            field_type: FieldType::OptionalNumber,
        },
        FieldDescriptor {
            label: t.settings_ai_connection_default(),
            field_type: FieldType::Bool,
        },
        FieldDescriptor {
            label: t.settings_ai_connection_subagents(),
            field_type: FieldType::Enum,
        },
        FieldDescriptor {
            label: t.settings_ai_connection_max_requests(),
            field_type: FieldType::Number,
        },
        FieldDescriptor {
            label: t.settings_ai_connection_reviewer(),
            field_type: FieldType::Enum,
        },
        FieldDescriptor {
            label: t.settings_ai_connection_context_limit(),
            field_type: FieldType::OptionalNumber,
        },
        FieldDescriptor {
            label: t.settings_agent_api_key(),
            field_type: FieldType::Enum,
        },
        FieldDescriptor {
            label: t.settings_ai_connection_attribution(),
            field_type: FieldType::Bool,
        },
        FieldDescriptor {
            label: t.settings_ai_connection_reasoning_budget(),
            field_type: FieldType::Number,
        },
        FieldDescriptor {
            label: t.settings_agent_reasoning(),
            field_type: FieldType::Enum,
        },
        FieldDescriptor {
            label: t.settings_agent_subagents_model(),
            field_type: FieldType::Enum,
        },
        FieldDescriptor {
            label: t.settings_agent_auto_reviewer_model(),
            field_type: FieldType::Enum,
        },
    ]
}

/// How the subagents' `side` of `connection` reads: a connection's name, or
/// for an empty one the connection itself — none, for a CLI agent on tools
/// of its own, which cannot run them — followed by the model it names.
fn subagents_label(connection: &Connection, side: &SideModel) -> String {
    let t = i18n::t();
    match side.connection.as_str() {
        "" if !connection.runs_subagents() => t.settings_value_none().to_string(),
        "" => with_model(t.settings_ai_connection_subagents_own().to_string(), side),
        name => with_model(name.to_string(), side),
    }
}

/// How the subagents of `connection` read on its page: what it names, or
/// for nothing named the default, `[ai.subagents]`, it falls to — none, as
/// it is, when that runs nothing here.
fn subagents_value(connection: &Connection, default: &SideModel) -> String {
    if !connection.subagents.is_unset() {
        return subagents_label(connection, &connection.subagents);
    }
    subagents_default(connection, default)
}

/// How the default subagents, `default`, read on `connection`'s page.
fn subagents_default(connection: &Connection, default: &SideModel) -> String {
    let t = i18n::t();
    if default.connection.trim().is_empty() && !connection.runs_subagents() {
        return t.settings_value_none().to_string();
    }
    t.settings_value_default_fmt(&subagents_label(connection, default))
}

/// How the model of a connection's `side` reads: the model it names, the
/// model of its connection for none, or for a side left unset the model of
/// `default`, the `[ai]` one it falls to.
fn side_model_value(side: &SideModel, default: &SideModel) -> String {
    let t = i18n::t();
    let of = |side: &SideModel| match side.model.trim() {
        "" => t.settings_agent_auto_reviewer_model_default().to_string(),
        model => model.to_string(),
    };
    if side.is_unset() {
        t.settings_value_default_fmt(&of(default))
    } else {
        of(side)
    }
}

/// Name `model` on `side`. A side left unset takes the connection of the
/// default it showed, `default`, so a model typed there is one of that
/// connection's.
fn set_side_model(side: &mut SideModel, default: &SideModel, model: &str) {
    if side.is_unset() {
        if model.is_empty() {
            return;
        }
        side.connection = default.connection.trim().to_string();
    }
    side.model = model.to_string();
}

/// `label` of a side model, followed by the model it names, when it names
/// one: the page picks a connection, the file may name a model of it too.
fn with_model(label: String, side: &SideModel) -> String {
    match side.model.trim() {
        "" => label,
        model => format!("{label} · {model}"),
    }
}

/// Which of the dropdown's `values` `side` is: the first, the default, for
/// one left unset; none for a model named without a connection.
fn side_choice(values: &[String], side: &SideModel) -> Option<usize> {
    if side.is_unset() {
        return Some(0);
    }
    let name = side.connection.trim();
    values.iter().position(|v| !name.is_empty() && v == name)
}

/// Point `side` at connection `name`, or for an empty one leave it to the
/// default; a model named for the connection it was on does not carry over
/// to another.
fn point_side(side: &mut SideModel, name: &str) {
    if name.is_empty() || side.connection != name {
        *side = SideModel::from(name);
    }
}

/// Point `side`, when it is on connection `old`, at `new`: a rename keeps
/// its model, a removal (an empty `new`) drops it with the connection.
fn retarget_side(side: &mut SideModel, old: &str, new: &str) {
    if side.connection == old {
        side.connection = new.to_string();
        if new.is_empty() {
            side.model.clear();
        }
    }
}

/// Point the agents' routes (`[ai.agents.<name>]`) on `old` at `new`; an
/// empty `new` drops the connection with the model and level named for it,
/// and a route left with nothing goes.
fn retarget_routes(ai: &mut termide_config::AiSettings, old: &str, new: &str) {
    for route in ai.agents.values_mut() {
        if route.connection.trim() == old {
            if new.is_empty() {
                *route = termide_config::AgentRoute::default();
            } else {
                route.connection = new.to_string();
            }
        }
    }
    ai.agents.retain(|_, route| !route.is_unset());
}

/// The side model field `index` of the page edits on `connection`: the
/// subagents' or the reviewer's.
fn side_mut(connection: &mut Connection, index: usize) -> Option<&mut SideModel> {
    match index {
        SUBAGENTS => Some(&mut connection.subagents),
        REVIEWER => Some(&mut connection.reviewer),
        _ => None,
    }
}

/// The providers, as the config names them. OpenAI/Anthropic compatible
/// are wire protocols the built-in loop speaks (base_url picks the actual
/// server); Claude Code, Codex and Gemini CLI drive their CLI over ACP.
fn provider_values() -> Vec<String> {
    PROVIDER_VALUES.iter().map(|s| s.to_string()).collect()
}

/// A bound as its row reads: the number, or no limit for 0.
fn limit_value(n: u64) -> String {
    if n == 0 {
        i18n::t().settings_value_no_limit().to_string()
    } else {
        n.to_string()
    }
}

/// The name a connection gets from its provider until the user names it.
fn provider_slug(provider: &str) -> &str {
    match provider {
        "openai_compatible" => "openai",
        "anthropic_compatible" => "anthropic",
        "claude_code" => "claude-code",
        "gemini_cli" => "gemini-cli",
        other => other,
    }
}

impl SettingsModal {
    /// The name of the connection the page has open.
    pub(super) fn open_connection_name(&self) -> Option<&str> {
        self.open_page_key(SettingsTab::Connection)
    }

    fn edited(&self) -> Option<&Connection> {
        self.config.ai.connections.get(self.open_connection_name()?)
    }

    fn edited_mut(&mut self) -> Option<&mut Connection> {
        let name = self.open_connection_name()?.to_string();
        self.config.ai.connections.get_mut(&name)
    }

    /// The side and the global default it falls to when it is unset.
    fn side_model(&self, index: usize) -> Option<(&SideModel, &SideModel)> {
        let connection = self.edited()?;
        match index {
            SUBAGENTS_MODEL => Some((&connection.subagents, &self.config.ai.subagents)),
            REVIEWER_MODEL => Some((&connection.reviewer, &self.config.ai.auto_reviewer)),
            _ => None,
        }
    }

    /// The connection whose models a side model field lists. An empty side
    /// connection means the session's connection, which is the page open.
    fn side_model_connection(&self, index: usize) -> Option<String> {
        let (side, default) = self.side_model(index)?;
        let side = if side.is_unset() { default } else { side };
        let name = if side.connection.trim().is_empty() {
            self.open_connection_name()?
        } else {
            side.connection.trim()
        };
        Some(name.to_string())
    }

    /// The fetched list belongs to one connection; do not show another
    /// connection's models in a side model dropdown.
    fn model_options_for(&self, connection: &str) -> &[(String, String)] {
        if self.model_options_owner.as_deref() == Some(connection) {
            &self.model_options
        } else {
            &[]
        }
    }

    /// The open connection's fetched list, if it is the current one.
    fn open_model_options(&self) -> &[(String, String)] {
        self.open_connection_name()
            .map_or(&[], |name| self.model_options_for(name))
    }

    /// The name of connection row `index`: the connections by name.
    pub(super) fn connection_name(&self, index: usize) -> Option<String> {
        self.config.ai.connections.keys().nth(index).cloned()
    }

    /// The AI tab's rows for the connections: a heading, one row each, the
    /// row that adds one.
    pub(super) fn connection_list_rows(&self) -> Vec<ContentRow> {
        let mut rows = vec![ContentRow::Header(i18n::t().settings_header_connections())];
        rows.extend((0..self.config.ai.connections.len()).map(ContentRow::Connection));
        rows.push(ContentRow::ConnectionAdd);
        rows
    }

    /// The rows of the connection page. A CLI agent brings its endpoint,
    /// key and window, so only its model (pre-selected over ACP) and, where
    /// it has a setting for it, a smaller window apply; prefill progress is
    /// an OpenAI-compatible request field.
    pub(super) fn connection_page_rows(&self) -> Vec<ContentRow> {
        use ContentRow::{Field, Header, PageButtons, Spacer};
        let cli = self.edited().is_some_and(Connection::is_cli);
        let mut rows = vec![
            Header(i18n::t().settings_header_connection()),
            Field(NAME),
            Field(PROVIDER),
        ];
        if !cli {
            rows.extend([Field(BASE_URL), Field(API_KEY), Field(API_KEY_ENV)]);
            // The switch is shown only where it means something: an endpoint
            // that files usage by the app that sent it. Anywhere else there is
            // nothing to switch, so there is no row — and as the row goes, so
            // does what it was switched on for. It follows the URL the page
            // holds, so it is there once its field is left, without waiting
            // for the settings to be saved.
            if self
                .edited()
                .is_some_and(|c| termide_config::attribution_of(&c.base_url).is_some())
            {
                rows.push(Field(APP_ATTRIBUTION));
            }
        }
        rows.push(Field(MODEL));
        if cli {
            rows.push(Field(REASONING));
        } else {
            rows.push(Field(CONTEXT_WINDOW));
        }
        if self.edited().is_some_and(Connection::takes_context_limit) {
            rows.push(Field(CONTEXT_LIMIT));
        }
        // A CLI agent's requests go through its own process, not termide's.
        if !cli {
            rows.push(Field(MAX_REQUESTS));
            // termide's own loop cuts the reasoning; a CLI agent runs its own.
            rows.push(Field(REASONING_BUDGET));
        }
        rows.extend([
            Field(SUBAGENTS),
            Field(SUBAGENTS_MODEL),
            Field(REVIEWER),
            Field(REVIEWER_MODEL),
            Field(DEFAULT),
            Spacer,
            PageButtons,
        ]);
        rows
    }

    /// Add an OpenAI-compatible connection and open it.
    /// The first one becomes the default; a later one leaves the default
    /// where it was, pinned by name so it cannot move to the newcomer.
    pub(super) fn add_connection(&mut self) {
        let connection = Connection::default();
        let name = self.unused_name(provider_slug(&connection.provider), None);
        self.config.ai.connection = self
            .config
            .ai
            .default_connection()
            .unwrap_or(&name)
            .to_string();
        self.config.ai.connections.insert(name.clone(), connection);
        self.mark_dirty();
        self.show_connection(name, true);
    }

    /// Open connection `name` on its page.
    pub(super) fn open_connection(&mut self, name: String) {
        if self.config.ai.connections.contains_key(&name) {
            self.show_connection(name, false);
        }
    }

    fn show_connection(&mut self, name: String, auto_named: bool) {
        self.show_page(PageKind::Connection { auto_named }, name);
        self.refetch_models();
    }

    /// Remove connection `name`; new sessions then start on the first left.
    pub(super) fn delete_connection(&mut self, name: &str) {
        if self.config.ai.connections.remove(name).is_none() {
            return;
        }
        self.retarget_side_models(name, "");
        self.stored_api_keys.remove(name);
        self.api_key_changes.push(ApiKeyChange::Remove {
            connection: name.to_string(),
        });
        // The default moves to the first left, named, so it stays put.
        if self.config.ai.connection == name {
            self.config.ai.connection = self
                .config
                .ai
                .connections
                .keys()
                .next()
                .cloned()
                .unwrap_or_default();
        }
        if self.open_connection_name() == Some(name) {
            self.page = None;
            self.enum_picker = None;
            self.editing = false;
        }
        self.mark_dirty();
        let last = self.last_selectable_row();
        self.field_cursor = self.field_cursor.min(last);
        if !self
            .content_rows()
            .get(self.field_cursor)
            .is_some_and(ContentRow::is_selectable)
        {
            self.field_cursor = self.first_selectable_row();
        }
    }

    /// `base`, or `base-2`, `base-3`… — the first no other connection has.
    fn unused_name(&self, base: &str, own: Option<&str>) -> String {
        let taken = |name: &str| Some(name) != own && self.config.ai.connections.contains_key(name);
        if !taken(base) {
            return base.to_string();
        }
        (2..)
            .map(|n| format!("{base}-{n}"))
            .find(|name| !taken(name))
            .expect("some suffix is free")
    }

    /// What the open connection runs differently from a model termide talks
    /// to directly: a CLI agent keeps its own conversation loop, and Codex and
    /// Gemini CLI their prompt and tools too. `None` for an endpoint, which termide runs whole.
    pub(super) fn connection_hint(&self) -> Option<&'static str> {
        let t = i18n::t();
        match self.edited()?.provider.as_str() {
            "claude_code" => Some(t.settings_ai_connection_hint_claude_code()),
            "codex" => Some(t.settings_ai_connection_hint_codex()),
            "gemini_cli" => Some(t.settings_ai_connection_hint_gemini_cli()),
            _ => None,
        }
    }

    /// A connection page field's value as the row shows it.
    pub(super) fn connection_value(&self, index: usize) -> String {
        let Some(connection) = self.edited() else {
            return String::new();
        };
        match index {
            NAME => self.open_connection_name().unwrap_or_default().to_string(),
            PROVIDER => provider_label(&connection.provider),
            BASE_URL => empty_or(&connection.base_url),
            // A key pasted where a variable's name belongs is not shown.
            API_KEY_ENV if connection.api_key_env_looks_like_key() => "********".to_string(),
            API_KEY_ENV => empty_or(&connection.api_key_env),
            API_KEY => self.api_key_state().to_string(),
            MODEL => {
                let model = if connection.model.is_empty() {
                    i18n::t().settings_ai_model_auto().to_string()
                } else {
                    // The listed model's label, as its dropdown shows it.
                    let at = self
                        .open_model_options()
                        .iter()
                        .position(|(id, _)| *id == connection.model);
                    at.and_then(|at| {
                        model_option_labels(self.open_model_options())
                            .into_iter()
                            .nth(at)
                    })
                    .unwrap_or_else(|| connection.model.clone())
                };
                self.while_loading(model)
            }
            CONTEXT_WINDOW => connection.context_window_fallback.map_or_else(
                || {
                    i18n::t().settings_value_default_fmt(
                        &termide_config::DEFAULT_CONTEXT_WINDOW_FALLBACK.to_string(),
                    )
                },
                |n| n.to_string(),
            ),
            CONTEXT_LIMIT => connection.context_window_limit.map_or_else(
                || i18n::t().settings_value_auto().to_string(),
                |n| n.to_string(),
            ),
            DEFAULT => bool_str(self.config.ai.default_connection() == self.open_connection_name()),
            SUBAGENTS => subagents_value(connection, &self.config.ai.subagents),
            SUBAGENTS_MODEL => side_model_value(&connection.subagents, &self.config.ai.subagents),
            REVIEWER_MODEL => side_model_value(&connection.reviewer, &self.config.ai.auto_reviewer),
            MAX_REQUESTS => limit_value(connection.max_concurrent_requests.into()),
            REASONING_BUDGET => limit_value(connection.reasoning_budget),
            REVIEWER => self.reviewer_label(&connection.reviewer),
            APP_ATTRIBUTION => bool_str(connection.app_attribution),
            REASONING => {
                let level = self.reasoning_label(&connection.reasoning);
                self.while_loading(level)
            }
            _ => String::new(),
        }
    }

    /// `value` behind a spinner while the models are on their way.
    fn while_loading(&self, value: String) -> String {
        if self.models_loading {
            format!("{} {value}", termide_config::constants::spinner_frame())
        } else {
            value
        }
    }

    /// How reasoning level `value` reads: the agent's own name for it, or
    /// for an empty one the agent's default.
    fn reasoning_label(&self, value: &str) -> String {
        if value.is_empty() {
            return i18n::t().settings_ai_reasoning_auto().to_string();
        }
        self.reasoning_options
            .iter()
            .find(|(id, _)| id == value)
            .map_or_else(|| value.to_string(), |(_, name)| name.clone())
    }

    /// The reasoning dropdown: the agent's default first, then the levels it
    /// offers for the chosen model, with the stored one kept present.
    fn reasoning_enum_options(&self, current: &str) -> EnumOptions {
        let mut values: Vec<String> = std::iter::once(String::new())
            .chain(self.reasoning_options.iter().map(|(id, _)| id.clone()))
            .collect();
        if !values.iter().any(|v| v == current) {
            values.push(current.to_string());
        }
        let labels = values.iter().map(|v| self.reasoning_label(v)).collect();
        let current = values.iter().position(|v| v == current);
        EnumOptions {
            values,
            labels,
            current,
        }
    }

    /// How the reviewer `side` of a connection reads: a connection's name
    /// and the model it names, or for an unset one the default,
    /// `[ai.auto_reviewer]`, it falls to.
    fn reviewer_label(&self, side: &SideModel) -> String {
        let t = i18n::t();
        let named = |side: &SideModel| {
            let name = if side.connection.is_empty() {
                t.settings_agent_auto_reviewer_session()
            } else {
                &side.connection
            };
            with_model(name.to_string(), side)
        };
        if side.is_unset() {
            t.settings_value_default_fmt(&named(&self.config.ai.auto_reviewer))
        } else {
            named(side)
        }
    }

    /// A text field's value as it is edited: the stored text, without the
    /// placeholder its row shows for an empty or default one.
    pub(super) fn connection_edit_text(&self, index: usize) -> String {
        let Some(connection) = self.edited() else {
            return String::new();
        };
        match index {
            NAME => self.open_connection_name().unwrap_or_default().to_string(),
            BASE_URL => connection.base_url.clone(),
            API_KEY_ENV => connection.api_key_env.clone(),
            MODEL => connection.model.clone(),
            CONTEXT_WINDOW => connection
                .context_window_fallback
                .map(|n| n.to_string())
                .unwrap_or_default(),
            CONTEXT_LIMIT => connection
                .context_window_limit
                .map(|n| n.to_string())
                .unwrap_or_default(),
            MAX_REQUESTS => connection.max_concurrent_requests.to_string(),
            REASONING_BUDGET => connection.reasoning_budget.to_string(),
            SUBAGENTS_MODEL => connection.subagents.model.clone(),
            REVIEWER_MODEL => connection.reviewer.model.clone(),
            _ => String::new(),
        }
    }

    /// Toggle one of the page's two switches.
    ///
    /// [`APP_ATTRIBUTION`] is the connection's own. [`DEFAULT`] picks which
    /// connection new sessions start on: exactly one is the default, so turned
    /// off it moves to the first other connection by name, and the only one
    /// stays on.
    pub(super) fn toggle_connection_field(&mut self, index: usize) {
        let Some(name) = self.open_connection_name().map(str::to_string) else {
            return;
        };
        if index == APP_ATTRIBUTION {
            let Some(connection) = self.config.ai.connections.get_mut(&name) else {
                return;
            };
            connection.app_attribution = !connection.app_attribution;
            self.mark_dirty();
            return;
        }
        if index != DEFAULT {
            return;
        }
        if self.config.ai.default_connection() != Some(name.as_str()) {
            self.config.ai.connection = name;
        } else if let Some(other) = self.config.ai.connections.keys().find(|n| **n != name) {
            self.config.ai.connection = other.clone();
        } else {
            return;
        }
        self.mark_dirty();
    }

    /// The choices of the page's dropdowns: the provider, and the model.
    pub(super) fn connection_enum_options(&self, index: usize) -> Option<EnumOptions> {
        let connection = self.edited()?;
        match index {
            PROVIDER => {
                // Listed by label.
                let values = provider_values();
                let labels = PROVIDER_VALUES.iter().map(|v| provider_label(v)).collect();
                let current = values.iter().position(|v| *v == connection.provider);
                Some(EnumOptions {
                    values,
                    labels,
                    current,
                })
            }
            MODEL => {
                let name = self.open_connection_name()?;
                Some(model_enum_options(
                    &connection.model,
                    self.model_options_for(name),
                ))
            }
            SUBAGENTS_MODEL | REVIEWER_MODEL => {
                let (side, _) = self.side_model(index)?;
                let name = self.side_model_connection(index)?;
                Some(model_enum_options(
                    &side.model,
                    self.model_options_for(&name),
                ))
            }
            REASONING => Some(self.reasoning_enum_options(&connection.reasoning)),
            API_KEY => Some(self.api_key_options(connection)),
            REVIEWER => {
                let values = self.reviewer_choices();
                let labels = values
                    .iter()
                    .map(|v| self.reviewer_label(&SideModel::from(v.as_str())))
                    .collect();
                let current = side_choice(&values, &connection.reviewer);
                Some(EnumOptions {
                    values,
                    labels,
                    current,
                })
            }
            SUBAGENTS => {
                let values = self.subagents_choices();
                let labels = values
                    .iter()
                    .map(|value| match value.as_str() {
                        "" => subagents_default(connection, &self.config.ai.subagents),
                        name => name.to_string(),
                    })
                    .collect();
                let current = side_choice(&values, &connection.subagents);
                Some(EnumOptions {
                    values,
                    labels,
                    current,
                })
            }
            _ => None,
        }
    }

    /// Store the value chosen in one of the page's dropdowns.
    pub(super) fn apply_connection_enum(&mut self, index: usize, value: &str) {
        match index {
            PROVIDER => self.set_connection_provider(value),
            MODEL => self.set_connection_model(value),
            REASONING => {
                if let Some(connection) = self.edited_mut() {
                    connection.reasoning = value.to_string();
                }
            }
            SUBAGENTS | REVIEWER => {
                if let Some(side) = self.edited_mut().and_then(|c| side_mut(c, index)) {
                    point_side(side, value);
                }
            }
            SUBAGENTS_MODEL | REVIEWER_MODEL => self.apply_connection_text(index, value),
            API_KEY => self.apply_api_key_choice(value),
            _ => {}
        }
    }

    /// Step the provider, the subagents' connection or the reviewer with
    /// Left/Right, wrapping.
    pub(super) fn cycle_connection_field(&mut self, index: usize, forward: bool) {
        let choices = match index {
            SUBAGENTS => self.subagents_choices(),
            REVIEWER => self.reviewer_choices(),
            PROVIDER => {
                let Some(mut provider) = self.edited().map(|c| c.provider.clone()) else {
                    return;
                };
                step_value(&mut provider, &provider_values(), forward);
                self.set_connection_provider(&provider);
                return;
            }
            _ => return,
        };
        if let Some(side) = self.edited_mut().and_then(|c| side_mut(c, index)) {
            let mut name = side.connection.clone();
            step_value(&mut name, &choices, forward);
            point_side(side, &name);
        }
    }

    /// Store a text field typed on the page.
    pub(super) fn apply_connection_text(&mut self, index: usize, text: &str) {
        let text = text.trim();
        if index == NAME {
            self.rename_connection(text);
            return;
        }
        let changes_endpoint = matches!(index, BASE_URL | API_KEY_ENV);
        let (subagents, reviewer) = (
            self.config.ai.subagents.clone(),
            self.config.ai.auto_reviewer.clone(),
        );
        let Some(connection) = self.edited_mut() else {
            return;
        };
        match index {
            BASE_URL if text.is_empty() => connection.base_url = Connection::default().base_url,
            BASE_URL => connection.base_url = text.to_string(),
            API_KEY_ENV => connection.api_key_env = text.to_string(),
            SUBAGENTS_MODEL => set_side_model(&mut connection.subagents, &subagents, text),
            REVIEWER_MODEL => set_side_model(&mut connection.reviewer, &reviewer, text),
            MODEL => {
                self.set_connection_model(text);
                return;
            }
            _ => {}
        }
        if changes_endpoint {
            self.request_models();
        }
    }

    /// Store the open connection's model. A CLI agent offers reasoning
    /// levels by model, so its levels are asked for anew, and a stored level
    /// the new model does not offer goes back to the agent's default once
    /// they are in.
    fn set_connection_model(&mut self, model: &str) {
        let Some(connection) = self.edited_mut() else {
            return;
        };
        if connection.model == model {
            return;
        }
        connection.model = model.to_string();
        if connection.is_cli() {
            self.reasoning_check = true;
            self.request_models();
        }
    }

    /// Store a number typed on the page: how many requests the connection
    /// serves at once, or how many tokens a call may reason; 0 for no bound.
    pub(super) fn apply_connection_number(&mut self, index: usize, value: u64) {
        let Some(connection) = self.edited_mut() else {
            return;
        };
        match index {
            MAX_REQUESTS => {
                connection.max_concurrent_requests = u32::try_from(value).unwrap_or(u32::MAX);
            }
            REASONING_BUDGET => connection.reasoning_budget = value,
            _ => {}
        }
    }

    /// Store a window typed on the page: the fallback window, or a CLI
    /// agent's limit; `None` is the default. A limit below the least the
    /// agent takes is refused, and the page says why.
    pub(super) fn apply_connection_window(&mut self, index: usize, window: Option<u64>) {
        let Some(connection) = self.edited_mut() else {
            return;
        };
        if index != CONTEXT_LIMIT {
            connection.context_window_fallback = window;
            return;
        }
        let least = connection.min_context_limit();
        let error = match (window, least) {
            (Some(window), Some(least)) if window < least => Some((
                CONTEXT_LIMIT,
                i18n::t().settings_ai_connection_context_limit_min_fmt(&least.to_string()),
            )),
            _ => {
                connection.context_window_limit = window;
                None
            }
        };
        if let Some(edit) = self.open_page_mut(SettingsTab::Connection) {
            edit.error = error;
        }
    }

    /// Rename the open connection, unless the name is empty or another's.
    fn rename_connection(&mut self, name: &str) {
        let Some(old) = self.open_connection_name().map(str::to_string) else {
            return;
        };
        if name == old {
            return;
        }
        if name.is_empty() || self.config.ai.connections.contains_key(name) {
            if let Some(edit) = self.open_page_mut(SettingsTab::Connection) {
                edit.error = Some((
                    NAME,
                    i18n::t().settings_ai_connection_name_taken().to_string(),
                ));
            }
            return;
        }
        self.move_connection(&old, name);
        if let Some(edit) = self.open_page_mut(SettingsTab::Connection) {
            edit.kind = PageKind::Connection { auto_named: false };
            edit.error = None;
        }
    }

    /// Move connection `old` to key `new`, keeping it the default if it was.
    fn move_connection(&mut self, old: &str, new: &str) {
        let Some(connection) = self.config.ai.connections.remove(old) else {
            return;
        };
        self.config
            .ai
            .connections
            .insert(new.to_string(), connection);
        if self.stored_api_keys.remove(old) {
            self.stored_api_keys.insert(new.to_string());
        }
        self.api_key_changes.push(ApiKeyChange::Rename {
            from: old.to_string(),
            to: new.to_string(),
        });
        if self.config.ai.connection == old {
            self.config.ai.connection = new.to_string();
        }
        self.retarget_side_models(old, new);
        if let Some(edit) = self.open_page_mut(SettingsTab::Connection) {
            edit.key = new.to_string();
        }
    }

    /// Point the side models on `old` — the connections' reviewers and
    /// subagents, and the `[ai]` defaults — at `new`; an empty `new` hands
    /// them to what they fall back to.
    fn retarget_side_models(&mut self, old: &str, new: &str) {
        let ai = &mut self.config.ai;
        for connection in ai.connections.values_mut() {
            retarget_side(&mut connection.subagents, old, new);
            retarget_side(&mut connection.reviewer, old, new);
        }
        for side in [
            &mut ai.auto_reviewer,
            &mut ai.subagents,
            &mut ai.goal_judge,
            &mut ai.handoff,
        ] {
            retarget_side(side, old, new);
        }
        retarget_routes(ai, old, new);
    }

    /// What the open connection's reviewer can run on: the default,
    /// `[ai.auto_reviewer]` (empty), or any connection — a CLI agent reviews
    /// through its subscription.
    fn reviewer_choices(&self) -> Vec<String> {
        std::iter::once(String::new())
            .chain(self.config.ai.connections.keys().cloned())
            .collect()
    }

    /// What the open connection's subagents can run on: the default,
    /// `[ai.subagents]` (empty), or a connection that runs them, itself
    /// included — termide's loop on a model, or a copy of Claude Code; Codex
    /// and Gemini CLI keep tools of their own.
    fn subagents_choices(&self) -> Vec<String> {
        std::iter::once(String::new())
            .chain(
                self.config
                    .ai
                    .connections
                    .iter()
                    .filter(|(_, connection)| connection.runs_subagents())
                    .map(|(name, _)| name.clone()),
            )
            .collect()
    }

    /// Switch the open connection's provider. A CLI agent brings its own
    /// endpoint, key and window, so those go back to their defaults (and out
    /// of the saved file); the model stays, as the one to pre-select.
    fn set_connection_provider(&mut self, provider: &str) {
        let Some(connection) = self.edited_mut() else {
            return;
        };
        connection.provider = provider.to_string();
        // Each agent names its levels its own way.
        connection.reasoning.clear();
        let cli = connection.is_cli();
        if cli {
            let defaults = Connection::default();
            connection.base_url = defaults.base_url;
            connection.api_key_env = defaults.api_key_env;
            connection.context_window_fallback = defaults.context_window_fallback;
            connection.max_concurrent_requests = defaults.max_concurrent_requests;
            connection.reasoning_budget = defaults.reasoning_budget;
        }
        // Only an agent with a setting for it keeps a limit, one it takes.
        let limit_taken = connection.takes_context_limit()
            && connection
                .context_window_limit
                .zip(connection.min_context_limit())
                .is_none_or(|(limit, least)| limit >= least);
        if !limit_taken {
            connection.context_window_limit = None;
        }
        let auto = self.page.as_ref().map(|page| page.kind)
            == Some(PageKind::Connection { auto_named: true });
        if let (true, Some(old)) = (auto, self.open_connection_name().map(str::to_string)) {
            let new = self.unused_name(provider_slug(provider), Some(&old));
            self.move_connection(&old, &new);
        }
        // Codex and Gemini CLI cannot run the subagents others sent to it.
        let runs_subagents = self.edited().is_some_and(Connection::runs_subagents);
        if let (false, Some(name)) = (
            runs_subagents,
            self.open_connection_name().map(str::to_string),
        ) {
            let ai = &mut self.config.ai;
            for connection in ai.connections.values_mut() {
                retarget_side(&mut connection.subagents, &name, "");
            }
            retarget_side(&mut ai.subagents, &name, "");
            retarget_routes(ai, &name, "");
        }
        self.refetch_models();
    }

    /// Drop the models and levels listed for the connection the page had,
    /// and ask for those of the one it has now.
    fn refetch_models(&mut self) {
        self.model_options.clear();
        self.reasoning_options.clear();
        self.reasoning_check = false;
        self.request_models();
    }

    /// Ask the app for the open connection's models — a CLI agent lists
    /// those of its login over ACP — and show the wait in the model field.
    fn request_models(&mut self) {
        let request = self
            .open_connection_name()
            .map(str::to_string)
            .zip(self.edited().cloned());
        self.model_options.clear();
        self.model_options_owner = request.as_ref().map(|(name, _)| name.clone());
        self.model_fetch_request = request;
        self.models_loading = self.model_fetch_request.is_some();
    }

    /// Ask for one connection's models, including a side call's connection.
    fn request_models_for(&mut self, name: String, connection: Connection) {
        self.model_options.clear();
        self.model_options_owner = Some(name.clone());
        self.model_fetch_request = Some((name, connection));
        self.models_loading = true;
    }

    /// Make sure a model dropdown has the list of the connection it edits.
    /// The page normally fetches the open connection on opening; a side model
    /// can name another one, so fetch that connection when its field opens.
    pub(super) fn ensure_model_options(&mut self, index: usize) {
        let name = match index {
            MODEL => self.open_connection_name().map(str::to_string),
            SUBAGENTS_MODEL | REVIEWER_MODEL => self.side_model_connection(index),
            _ => return,
        };
        let Some(name) = name else {
            return;
        };
        if self.model_options_owner.as_deref() == Some(name.as_str()) {
            return;
        }
        let Some(connection) = self.config.ai.connections.get(&name).cloned() else {
            return;
        };
        self.request_models_for(name, connection);
    }

    /// The connection, by name, whose models the model dropdown waits for,
    /// once: the app fetches them off-thread and hands them back with
    /// [`SettingsModal::set_model_options`].
    pub fn take_model_fetch_request(&mut self) -> Option<(String, Connection)> {
        self.model_fetch_request.take()
    }

    // === The API key in the password vault ===

    /// Tell which connections the password vault keeps an API key for.
    #[must_use]
    pub fn with_stored_api_keys(mut self, names: BTreeSet<String>) -> Self {
        self.stored_api_keys = names;
        self
    }

    /// The vault's API keys changed, or a change asked could not be made.
    pub fn set_stored_api_keys(&mut self, names: BTreeSet<String>) {
        self.stored_api_keys = names;
    }

    /// The changes to the vault's API keys asked since the last call, in
    /// order.
    pub fn take_api_key_changes(&mut self) -> Vec<ApiKeyChange> {
        std::mem::take(&mut self.api_key_changes)
    }

    /// The key pasted into `api_key_env` of `connection` is in the vault
    /// now: clear the field, if it still holds a key.
    pub fn forget_api_key_env(&mut self, connection: &str) {
        let Some(edited) = self.config.ai.connections.get_mut(connection) else {
            return;
        };
        if edited.api_key_env_looks_like_key() {
            edited.api_key_env.clear();
            self.mark_dirty();
        }
    }

    /// Whether the open connection's key is in the vault.
    fn has_stored_api_key(&self) -> bool {
        self.open_connection_name()
            .is_some_and(|name| self.stored_api_keys.contains(name))
    }

    /// How the API key row reads: kept in the vault, or not.
    fn api_key_state(&self) -> &'static str {
        let t = i18n::t();
        if self.has_stored_api_key() {
            t.settings_api_key_stored()
        } else {
            t.settings_api_key_not_stored()
        }
    }

    /// The API key dropdown: the state first, then what can be done — move
    /// a key pasted into the variable field (where these settings may set
    /// it), type a key, remove the one kept.
    fn api_key_options(&self, connection: &Connection) -> EnumOptions {
        let t = i18n::t();
        let stored = self.has_stored_api_key();
        let mut entries = vec![(String::new(), self.api_key_state().to_string())];
        if connection.api_key_env_looks_like_key() && !self.is_global_only(API_KEY_ENV) {
            entries.push((
                API_KEY_MOVE_ENV.to_string(),
                t.settings_api_key_move_env().to_string(),
            ));
        }
        let enter = if stored {
            t.settings_api_key_replace()
        } else {
            t.settings_api_key_enter()
        };
        entries.push((API_KEY_ENTER.to_string(), enter.to_string()));
        if stored {
            entries.push((
                API_KEY_REMOVE.to_string(),
                t.settings_api_key_remove().to_string(),
            ));
        }
        let (values, labels) = entries.into_iter().unzip();
        EnumOptions {
            values,
            labels,
            current: Some(0),
        }
    }

    /// Act on an API key dropdown choice; typing a key is
    /// [`SettingsModal::store_api_key`]'s.
    fn apply_api_key_choice(&mut self, value: &str) {
        let Some(name) = self.open_connection_name().map(str::to_string) else {
            return;
        };
        match value {
            API_KEY_REMOVE => {
                self.stored_api_keys.remove(&name);
                self.api_key_changes
                    .push(ApiKeyChange::Remove { connection: name });
                self.request_models();
            }
            API_KEY_MOVE_ENV => {
                let Some(pasted) = self
                    .edited()
                    .filter(|c| c.api_key_env_looks_like_key())
                    .map(|c| SecretText::new(c.api_key_env.trim()))
                else {
                    return;
                };
                // The field is cleared once the key is safely stored.
                self.stored_api_keys.insert(name.clone());
                self.api_key_changes.push(ApiKeyChange::Store {
                    connection: name,
                    key: pasted,
                    from_env: true,
                });
                self.request_models();
            }
            _ => {}
        }
    }

    /// Keep `key`, typed into the API key field, for the open connection.
    pub(super) fn store_api_key(&mut self, key: &str) {
        let key = key.trim();
        let Some(name) = self.open_connection_name().map(str::to_string) else {
            return;
        };
        if key.is_empty() {
            return;
        }
        self.stored_api_keys.insert(name.clone());
        self.api_key_changes.push(ApiKeyChange::Store {
            connection: name,
            key: SecretText::new(key),
            from_env: false,
        });
        // The models may list now that the key is there.
        self.request_models();
    }

    /// Whether the field being edited is the API key, whose text is masked
    /// and never kept.
    pub(super) fn is_api_key_field(&self, index: usize) -> bool {
        self.field_tab() == SettingsTab::Connection && index == API_KEY
    }

    /// A warning a field of the open connection carries: a key pasted where
    /// the name of its variable belongs.
    pub(super) fn connection_warning(&self, index: usize) -> Option<&'static str> {
        (index == API_KEY_ENV && self.edited()?.api_key_env_looks_like_key())
            .then(|| i18n::t().settings_api_key_env_misuse())
    }
}

/// The dropdown for a model field: "auto" first — the model left to the
/// provider, stored as an empty id — then the fetched models (with the
/// current value kept present), then a "type an id" escape that opens inline
/// editing. With no fetched models — a CLI provider, or an endpoint that
/// cannot list — only auto, the current value and the escape show, so typing
/// still works. A model is labelled as the agent panel's picker labels it
/// (see [`model_labels`]).
pub(super) fn model_enum_options(current: &str, model_options: &[(String, String)]) -> EnumOptions {
    let mut values: Vec<String> = model_options.iter().map(|(id, _)| id.clone()).collect();
    let mut labels = model_option_labels(model_options);
    if !current.is_empty() && !values.iter().any(|v| v == current) {
        values.insert(0, current.to_string());
        labels.insert(0, current.to_string());
    }
    values.insert(0, String::new());
    labels.insert(0, i18n::t().settings_ai_model_auto().to_string());
    values.push(MODEL_TYPE_SENTINEL.to_string());
    labels.push(i18n::t().agent_model_other().to_string());
    let current_index = values.iter().position(|v| v == current);
    EnumOptions {
        values,
        labels,
        current: current_index,
    }
}

/// The labels of the fetched models, `(id, name)` each; a name equal to the
/// id stands for none.
fn model_option_labels(model_options: &[(String, String)]) -> Vec<String> {
    let listed: Vec<(&str, Option<&str>)> = model_options
        .iter()
        .map(|(id, name)| (id.as_str(), Some(name.as_str())))
        .collect();
    model_labels(&listed)
}

#[cfg(test)]
mod tests;
