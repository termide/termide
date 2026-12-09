//! The AI tab's connections: the rows that list them and the page that edits
//! one. The page edits the connection in place in the config, so the modal's
//! own Apply and Cancel cover it like every other field.

use std::collections::BTreeSet;

use termide_config::{Connection, SideModel};
use termide_core::SecretText;
use termide_i18n as i18n;
use unicode_width::UnicodeWidthStr;

use super::fields::{
    bool_str, empty_or, provider_label, step_value, ContentRow, EnumOptions, FieldDescriptor,
    FieldType, MODEL_TYPE_SENTINEL, PROVIDER_VALUES,
};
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

/// The API key dropdown's entries besides the current state, stored as an
/// empty value.
pub(super) const API_KEY_ENTER: &str = "\u{0}api-key-enter";
pub(super) const API_KEY_REMOVE: &str = "\u{0}api-key-remove";
pub(super) const API_KEY_MOVE_ENV: &str = "\u{0}api-key-move-env";

/// The connection page, while one is open.
#[derive(Debug, Clone)]
pub(super) struct ConnectionEdit {
    /// The connection's name: its key in `config.ai.connections`.
    pub name: String,
    /// Named after its provider until the user names it, so choosing another
    /// provider renames it too.
    pub auto_named: bool,
    /// Why the value typed last was refused, and the field it was typed in.
    pub error: Option<(usize, String)>,
    /// The button chosen on the buttons row: [`BACK`] or [`DELETE`].
    pub button: usize,
}

/// The page's buttons, left to right.
pub(super) const BACK: usize = 0;
pub(super) const DELETE: usize = 1;

/// Blank columns between the page's buttons.
const BUTTON_GAP: usize = 2;

/// The page's buttons as they are drawn, `[ label ]`, left to right.
pub(super) fn connection_buttons() -> [String; 2] {
    let t = i18n::t();
    [
        format!("[ {} ]", t.settings_ai_connection_back()),
        format!("[ {} ]", t.settings_ai_delete_connection()),
    ]
}

/// The column span of each of a page's two buttons, `labels` as drawn, on a
/// row starting at `x`.
pub(super) fn page_button_spans(labels: &[String; 2], x: usize) -> [(usize, usize); 2] {
    let [back, delete] = [labels[0].width(), labels[1].width()];
    let back = (x, x + back);
    let delete_x = back.1 + BUTTON_GAP;
    [back, (delete_x, delete_x + delete)]
}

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
            field_type: FieldType::OptionalText,
        },
        FieldDescriptor {
            label: t.settings_agent_auto_reviewer_model(),
            field_type: FieldType::OptionalText,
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
    /// Which tab's fields the content shows: the connection page's or the
    /// LSP server page's while one is open, the active tab's otherwise.
    pub(super) fn field_tab(&self) -> SettingsTab {
        if self.active_tab == SettingsTab::Ai && self.connection_edit.is_some() {
            SettingsTab::Connection
        } else if self.active_tab == SettingsTab::Lsp && self.lsp_server_edit.is_some() {
            SettingsTab::LspServer
        } else if self.active_tab == SettingsTab::Debug && self.debugger_edit.is_some() {
            SettingsTab::DebuggerPage
        } else {
            self.active_tab
        }
    }

    /// The name of the connection the page has open.
    pub(super) fn open_connection_name(&self) -> Option<&str> {
        self.connection_edit.as_ref().map(|edit| edit.name.as_str())
    }

    fn edited(&self) -> Option<&Connection> {
        self.config.ai.connections.get(self.open_connection_name()?)
    }

    fn edited_mut(&mut self) -> Option<&mut Connection> {
        let name = self.connection_edit.as_ref()?.name.clone();
        self.config.ai.connections.get_mut(&name)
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
        use ContentRow::{ConnectionButtons, Field, Header, Spacer};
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
            ConnectionButtons,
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
        self.connection_edit = Some(ConnectionEdit {
            name,
            auto_named,
            error: None,
            button: BACK,
        });
        self.enum_picker = None;
        self.editing = false;
        self.content_scroll = 0;
        self.field_cursor = self.first_selectable_row();
        self.model_options.clear();
        self.reasoning_options.clear();
        self.reasoning_check = false;
        self.request_models();
    }

    /// Back from the page to the list, on the row of the connection it had
    /// open.
    pub(super) fn close_connection(&mut self) {
        let Some(edit) = self.connection_edit.take() else {
            return;
        };
        self.enum_picker = None;
        self.editing = false;
        let index = self
            .config
            .ai
            .connections
            .keys()
            .position(|name| *name == edit.name);
        let rows = self.content_rows();
        self.field_cursor = index
            .and_then(|index| {
                rows.iter()
                    .position(|row| *row == ContentRow::Connection(index))
            })
            .unwrap_or_else(|| self.first_selectable_row());
    }

    /// Choose the button to the left or right on the buttons row.
    pub(super) fn step_connection_button(&mut self, forward: bool) {
        if let Some(edit) = self.connection_edit.as_mut() {
            edit.button = if forward { DELETE } else { BACK };
        }
    }

    /// Press the chosen button: back to the list, or delete the connection.
    pub(super) fn press_connection_button(&mut self) {
        let Some(edit) = self.connection_edit.as_ref() else {
            return;
        };
        if edit.button == DELETE {
            let name = edit.name.clone();
            self.delete_connection(&name);
        } else {
            self.close_connection();
        }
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
            self.connection_edit = None;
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
                    // The listed model's name, as its dropdown shows it.
                    self.model_options
                        .iter()
                        .find(|(id, _)| *id == connection.model)
                        .map_or_else(|| connection.model.clone(), |(_, name)| name.clone())
                };
                if self.models_loading {
                    format!("{} {model}", termide_config::constants::spinner_frame())
                } else {
                    model
                }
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
            MAX_REQUESTS if connection.max_concurrent_requests == 0 => {
                i18n::t().settings_value_no_limit().to_string()
            }
            MAX_REQUESTS => connection.max_concurrent_requests.to_string(),
            REASONING_BUDGET if connection.reasoning_budget == 0 => {
                i18n::t().settings_value_no_limit().to_string()
            }
            REASONING_BUDGET => connection.reasoning_budget.to_string(),
            REVIEWER => self.reviewer_label(&connection.reviewer),
            APP_ATTRIBUTION => bool_str(connection.app_attribution),
            REASONING => {
                let level = self.reasoning_label(&connection.reasoning);
                if self.models_loading {
                    format!("{} {level}", termide_config::constants::spinner_frame())
                } else {
                    level
                }
            }
            _ => String::new(),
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
                // OpenAI/Anthropic compatible are wire protocols the built-in
                // loop speaks (base_url picks the actual server); Claude Code,
                // Codex and Gemini CLI drive their CLI over ACP. Listed by label.
                let values: Vec<String> = PROVIDER_VALUES.iter().map(|s| s.to_string()).collect();
                let labels = PROVIDER_VALUES.iter().map(|v| provider_label(v)).collect();
                let current = values.iter().position(|v| *v == connection.provider);
                Some(EnumOptions {
                    values,
                    labels,
                    current,
                })
            }
            MODEL => Some(model_enum_options(&connection.model, &self.model_options)),
            REASONING => Some(self.reasoning_enum_options(&connection.reasoning)),
            API_KEY => Some(self.api_key_options(connection)),
            REVIEWER => {
                // Any connection reviews: a CLI agent through its subscription.
                let values: Vec<String> = std::iter::once(String::new())
                    .chain(self.config.ai.connections.keys().cloned())
                    .collect();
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
            SUBAGENTS => {
                if let Some(connection) = self.edited_mut() {
                    point_side(&mut connection.subagents, value);
                }
            }
            REVIEWER => {
                if let Some(connection) = self.edited_mut() {
                    point_side(&mut connection.reviewer, value);
                }
            }
            API_KEY => self.apply_api_key_choice(value),
            _ => {}
        }
    }

    /// Step the provider, the subagents' connection or the reviewer with
    /// Left/Right, wrapping.
    pub(super) fn cycle_connection_field(&mut self, index: usize, forward: bool) {
        if index == SUBAGENTS {
            let choices = self.subagents_choices();
            if let Some(connection) = self.edited_mut() {
                let mut name = connection.subagents.connection.clone();
                step_value(&mut name, &choices, forward);
                point_side(&mut connection.subagents, &name);
            }
            return;
        }
        if index == REVIEWER {
            let choices: Vec<String> = std::iter::once(String::new())
                .chain(self.config.ai.connections.keys().cloned())
                .collect();
            if let Some(connection) = self.edited_mut() {
                let mut name = connection.reviewer.connection.clone();
                step_value(&mut name, &choices, forward);
                point_side(&mut connection.reviewer, &name);
            }
            return;
        }
        if index != PROVIDER {
            return;
        }
        let Some(mut provider) = self.edited().map(|c| c.provider.clone()) else {
            return;
        };
        let values: Vec<String> = PROVIDER_VALUES.iter().map(|s| s.to_string()).collect();
        step_value(&mut provider, &values, forward);
        self.set_connection_provider(&provider);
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
        if let Some(edit) = self.connection_edit.as_mut() {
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
            if let Some(edit) = self.connection_edit.as_mut() {
                edit.error = Some((
                    NAME,
                    i18n::t().settings_ai_connection_name_taken().to_string(),
                ));
            }
            return;
        }
        self.move_connection(&old, name);
        if let Some(edit) = self.connection_edit.as_mut() {
            edit.auto_named = false;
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
        if let Some(edit) = self.connection_edit.as_mut() {
            edit.name = new.to_string();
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
        let auto = self.connection_edit.as_ref().is_some_and(|e| e.auto_named);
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
        }
        self.model_options.clear();
        self.reasoning_options.clear();
        self.reasoning_check = false;
        self.request_models();
    }

    /// Ask the app for the open connection's models — a CLI agent lists
    /// those of its login over ACP — and show the wait in the model field.
    fn request_models(&mut self) {
        self.model_fetch_request = self
            .open_connection_name()
            .map(str::to_string)
            .zip(self.edited().cloned());
        self.models_loading = self.model_fetch_request.is_some();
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
/// still works. A model shows its name, as the agent panel's picker does.
pub(super) fn model_enum_options(current: &str, model_options: &[(String, String)]) -> EnumOptions {
    let mut values: Vec<String> = model_options.iter().map(|(id, _)| id.clone()).collect();
    let mut labels: Vec<String> = model_options.iter().map(|(_, name)| name.clone()).collect();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Modal, ModalResult};
    use crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::{buffer::Buffer, layout::Rect};
    use termide_config::Config;

    use crate::settings::{FocusArea, SettingsResult};

    fn ai_modal(config: Config) -> SettingsModal {
        let mut modal = SettingsModal::new(config.clone(), config, false);
        modal.active_tab = SettingsTab::Ai;
        modal.focus = FocusArea::Content;
        modal
    }

    fn with_local() -> Config {
        let mut config = Config::default();
        config.ai.connections.insert(
            "local".into(),
            Connection {
                model: "qwen".into(),
                ..Connection::default()
            },
        );
        config
    }

    fn focus(modal: &mut SettingsModal, row: ContentRow) {
        modal.field_cursor = modal
            .content_rows()
            .iter()
            .position(|r| *r == row)
            .unwrap_or_else(|| panic!("{row:?} is not listed"));
    }

    fn press(modal: &mut SettingsModal, code: KeyCode) -> Option<ModalResult<SettingsResult>> {
        let chord = termide_core::KeyChord::identity(KeyEvent::new(code, KeyModifiers::NONE));
        modal.handle_key(chord).unwrap()
    }

    fn type_text(modal: &mut SettingsModal, text: &str) {
        for c in text.chars() {
            press(modal, KeyCode::Char(c));
        }
    }

    /// Type `text` into page field `field` over what it holds.
    fn edit(modal: &mut SettingsModal, field: usize, text: &str) {
        focus(modal, ContentRow::Field(field));
        press(modal, KeyCode::Enter);
        modal.edit_input.set_text("");
        type_text(modal, text);
        press(modal, KeyCode::Enter);
    }

    fn screen(modal: &mut SettingsModal) -> Vec<String> {
        let area = Rect::new(0, 0, 110, 40);
        let mut buf = Buffer::empty(area);
        modal.render(area, &mut buf, &termide_theme::Theme::default());
        (0..area.height)
            .map(|y| (0..area.width).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    #[test]
    fn an_added_connection_is_named_after_its_provider_until_named() {
        let mut modal = ai_modal(Config::default());
        focus(&mut modal, ContentRow::ConnectionAdd);
        press(&mut modal, KeyCode::Enter);
        assert_eq!(modal.open_connection_name(), Some("openai"));
        assert!(modal.save_pending);
        // The first one is the default, and as the only one it stays so.
        assert_eq!(modal.config.ai.connection, "openai");
        assert_eq!(modal.connection_value(DEFAULT), "true");
        modal.toggle_connection_field(DEFAULT);
        assert_eq!(modal.connection_value(DEFAULT), "true");

        // A CLI agent: renamed with it, and its endpoint fields go.
        edit(&mut modal, BASE_URL, "https://example/v1");
        modal.apply_connection_enum(PROVIDER, "claude_code");
        assert_eq!(modal.open_connection_name(), Some("claude-code"));
        let connection = &modal.config.ai.connections["claude-code"];
        assert_eq!(connection.base_url, Connection::default().base_url);
        assert!(!modal.content_rows().contains(&ContentRow::Field(BASE_URL)));
        assert!(modal.content_rows().contains(&ContentRow::Field(MODEL)));

        // Once named by hand the name stays.
        edit(&mut modal, NAME, "mine");
        modal.apply_connection_enum(PROVIDER, "codex");
        assert_eq!(modal.open_connection_name(), Some("mine"));
        let names: Vec<_> = modal.config.ai.connections.keys().cloned().collect();
        assert_eq!(names, ["mine"]);
        // A second one, first by name, leaves the default where it was; its
        // switch takes it over, and turned off hands it back.
        press(&mut modal, KeyCode::Esc);
        focus(&mut modal, ContentRow::ConnectionAdd);
        press(&mut modal, KeyCode::Enter);
        modal.apply_connection_enum(PROVIDER, "anthropic_compatible");
        assert_eq!(modal.open_connection_name(), Some("anthropic"));
        assert_eq!(modal.config.ai.default_connection(), Some("mine"));
        assert_eq!(modal.connection_value(DEFAULT), "false");
        modal.toggle_connection_field(DEFAULT);
        assert_eq!(modal.config.ai.default_connection(), Some("anthropic"));
        modal.toggle_connection_field(DEFAULT);
        assert_eq!(modal.config.ai.default_connection(), Some("mine"));
        // Backspace, like Esc, goes back to the list.
        press(&mut modal, KeyCode::Backspace);
        assert!(modal.connection_edit.is_none());
    }

    /// The identification switch is on the page only for an endpoint that
    /// files usage by the app that sent it, and it belongs to the connection.
    #[test]
    fn the_identification_switch_shows_only_where_it_means_something() {
        let mut modal = ai_modal(Config::default());
        focus(&mut modal, ContentRow::ConnectionAdd);
        press(&mut modal, KeyCode::Enter);
        // A local server keeps no such breakdown, so there is nothing to ask.
        edit(&mut modal, BASE_URL, "http://127.0.0.1:10000/v1");
        assert!(
            !modal
                .content_rows()
                .contains(&ContentRow::Field(APP_ATTRIBUTION)),
            "{:?}",
            modal.content_rows()
        );

        // OpenRouter files usage by app: the row appears, and on — termide
        // identifies itself there unless told not to. It follows the URL the
        // page holds, so it is there as its field is left, while nothing is
        // saved yet: no Apply, no reload. While the field is still open the
        // page shows the URL it had.
        focus(&mut modal, ContentRow::Field(BASE_URL));
        press(&mut modal, KeyCode::Enter);
        modal.edit_input.set_text("");
        type_text(&mut modal, "https://openrouter.ai/api/v1");
        assert!(!modal
            .content_rows()
            .contains(&ContentRow::Field(APP_ATTRIBUTION)));
        press(&mut modal, KeyCode::Enter);
        assert!(modal.save_pending, "the URL is set, not saved");
        assert!(modal
            .content_rows()
            .contains(&ContentRow::Field(APP_ATTRIBUTION)));
        assert_eq!(modal.connection_value(APP_ATTRIBUTION), "true");
        modal.toggle_connection_field(APP_ATTRIBUTION);
        assert_eq!(modal.connection_value(APP_ATTRIBUTION), "false");
        assert!(!modal.config.ai.connections["openai"].app_attribution);
        modal.toggle_connection_field(APP_ATTRIBUTION);
        assert!(modal.config.ai.connections["openai"].app_attribution);

        // A URL edit cancelled leaves the page as it was, row and all.
        focus(&mut modal, ContentRow::Field(BASE_URL));
        press(&mut modal, KeyCode::Enter);
        modal.edit_input.set_text("");
        type_text(&mut modal, "http://127.0.0.1:10000/v1");
        press(&mut modal, KeyCode::Esc);
        assert_eq!(
            modal.config.ai.connections["openai"].base_url,
            "https://openrouter.ai/api/v1"
        );
        assert!(modal
            .content_rows()
            .contains(&ContentRow::Field(APP_ATTRIBUTION)));

        // The endpoint changed back under a switch left on: the row goes, and
        // what is left configured sends nothing.
        edit(&mut modal, BASE_URL, "http://127.0.0.1:10000/v1");
        assert!(!modal
            .content_rows()
            .contains(&ContentRow::Field(APP_ATTRIBUTION)));
        assert_eq!(modal.config.ai.connections["openai"].attribution(), None);
    }

    #[test]
    fn a_name_that_is_empty_or_taken_is_refused() {
        let mut config = with_local();
        config.ai.connection = "local".into();
        config
            .ai
            .connections
            .insert("cloud".into(), Connection::default());
        let mut modal = ai_modal(config);
        modal.open_connection("cloud".into());
        edit(&mut modal, NAME, "local");
        assert_eq!(modal.open_connection_name(), Some("cloud"));
        assert!(modal.connection_edit.as_ref().unwrap().error.is_some());
        let shown = screen(&mut modal).join("\n");
        assert!(
            shown.contains(i18n::t().settings_ai_connection_name_taken()),
            "{shown}"
        );
        edit(&mut modal, NAME, "  ");
        assert_eq!(modal.open_connection_name(), Some("cloud"));
        // A free name goes through, and carries the default mark with it.
        modal.toggle_connection_field(DEFAULT);
        edit(&mut modal, NAME, "hosted");
        assert_eq!(modal.config.ai.connection, "hosted");
        assert!(modal.connection_edit.as_ref().unwrap().error.is_none());
    }

    #[test]
    fn the_page_edits_the_connection_it_has_open_with_the_mouse_too() {
        let mut modal = ai_modal(with_local());
        focus(&mut modal, ContentRow::Connection(0));
        press(&mut modal, KeyCode::Enter);
        let shown = screen(&mut modal);
        assert!(shown.iter().any(|row| row.contains("› local")), "{shown:?}");
        // A click on the provider row opens the dropdown of this connection's
        // provider, and the choice lands on it.
        let label = i18n::t().settings_agent_provider();
        let y = shown.iter().position(|row| row.contains(label)).unwrap();
        let x = shown[y].find(label).unwrap() as u16;
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y as u16,
            modifiers: KeyModifiers::NONE,
        };
        modal.handle_mouse(click, Rect::default()).unwrap();
        let picker = modal.enum_picker.as_mut().expect("the provider dropdown");
        assert_eq!(picker.field_index, PROVIDER);
        let options = modal.connection_enum_options(PROVIDER).unwrap();
        modal.enum_picker.as_mut().unwrap().cursor = options
            .values
            .iter()
            .position(|v| v == "anthropic_compatible")
            .unwrap();
        modal.commit_enum_picker();
        assert_eq!(
            modal.config.ai.connections["local"].provider,
            "anthropic_compatible"
        );
        // Esc goes back to the list, on the connection's row.
        press(&mut modal, KeyCode::Esc);
        assert!(modal.connection_edit.is_none());
        assert_eq!(modal.current_row(), Some(ContentRow::Connection(0)));
    }

    #[test]
    fn the_list_marks_the_default_and_del_removes_a_connection() {
        let mut config = with_local();
        config.ai.connections.insert(
            "cloud".into(),
            Connection {
                provider: "anthropic_compatible".into(),
                model: "claude-x".into(),
                ..Connection::default()
            },
        );
        config.ai.connection = "local".into();
        let mut modal = ai_modal(config);
        let shown = screen(&mut modal).join("\n");
        assert!(shown.contains("● local"), "{shown}");
        assert!(shown.contains("○ cloud"), "{shown}");
        assert!(shown.contains("OpenAI compatible · qwen"), "{shown}");

        // The other one becomes the default from its page.
        modal.open_connection("cloud".into());
        focus(&mut modal, ContentRow::Field(DEFAULT));
        press(&mut modal, KeyCode::Enter);
        assert_eq!(modal.config.ai.connection, "cloud");
        // Deleted from the page, the default falls back to what is left.
        focus(&mut modal, ContentRow::ConnectionButtons);
        press(&mut modal, KeyCode::Right);
        press(&mut modal, KeyCode::Enter);
        assert!(modal.connection_edit.is_none());
        assert_eq!(modal.config.ai.connection, "local");
        // And from the list with Del.
        focus(&mut modal, ContentRow::Connection(0));
        press(&mut modal, KeyCode::Delete);
        assert!(modal.config.ai.connections.is_empty());
        assert!(modal.config.ai.connection.is_empty());
        assert_eq!(modal.current_row(), Some(ContentRow::ConnectionAdd));
    }

    #[test]
    fn the_model_dropdown_lists_the_fetched_models_of_the_open_connection() {
        let mut modal = ai_modal(with_local());
        modal.open_connection("local".into());
        // Opening it asks the app for its models, once.
        let (name, asked) = modal.take_model_fetch_request().expect("a fetch request");
        assert_eq!((name.as_str(), asked.model.as_str()), ("local", "qwen"));
        assert!(modal.take_model_fetch_request().is_none());

        // Auto (left to the provider) comes first.
        let options = modal.connection_enum_options(MODEL).unwrap();
        assert_eq!(options.values, ["", "qwen", MODEL_TYPE_SENTINEL]);
        assert_eq!(options.labels[0], i18n::t().settings_ai_model_auto());
        modal.set_model_options(vec![
            ("a".into(), "a".into()),
            ("qwen".into(), "Qwen 3".into()),
        ]);
        let options = modal.connection_enum_options(MODEL).unwrap();
        assert_eq!(options.values, ["", "a", "qwen", MODEL_TYPE_SENTINEL]);
        // A model shows its name, the field as well as its dropdown.
        assert_eq!(options.labels[1..3], ["a", "Qwen 3"]);
        assert_eq!(options.current, Some(2));
        assert_eq!(modal.connection_value(MODEL), "Qwen 3");
        modal.apply_connection_enum(MODEL, "");
        assert!(modal.config.ai.connections["local"].model.is_empty());
        assert_eq!(
            modal.connection_value(MODEL),
            i18n::t().settings_ai_model_auto()
        );
        assert_eq!(
            modal.connection_enum_options(MODEL).unwrap().current,
            Some(0)
        );

        // The escape types an id by hand, starting from the stored id rather
        // than the auto label.
        modal.open_enum_picker(MODEL);
        modal.enum_picker.as_mut().unwrap().cursor = 3;
        focus(&mut modal, ContentRow::Field(MODEL));
        modal.commit_enum_picker();
        assert!(modal.editing);
        assert_eq!(modal.edit_input.text(), "");
        modal.edit_input.set_text("typed");
        press(&mut modal, KeyCode::Enter);
        assert_eq!(modal.config.ai.connections["local"].model, "typed");

        // Another endpoint asks again, and so does a CLI agent, which the
        // app starts to list the models of its login.
        edit(&mut modal, BASE_URL, "http://other/v1");
        assert!(modal.take_model_fetch_request().is_some());
        modal.apply_connection_enum(PROVIDER, "codex");
        let (_, asked) = modal.take_model_fetch_request().expect("a fetch request");
        assert_eq!(asked.provider, "codex");
    }

    #[test]
    fn the_model_dropdown_shows_its_longest_name_whole() {
        let mut modal = ai_modal(with_local());
        modal.open_connection("local".into());
        modal.set_model_options(vec![
            ("qwen".into(), "Qwen 3".into()),
            ("g".into(), "Google: Gemini 4 Pro Preview".into()),
        ]);
        focus(&mut modal, ContentRow::Field(MODEL));
        modal.open_enum_picker(MODEL);
        let rows = screen(&mut modal);
        let row = rows
            .iter()
            .find(|row| row.contains("Google: Gemini"))
            .expect("the dropdown is drawn");
        assert!(row.contains("Google: Gemini 4 Pro Preview │"), "{row}");
        let auto = i18n::t().settings_ai_model_auto();
        assert!(rows.iter().any(|row| row.contains(auto)), "{rows:#?}");
    }

    #[test]
    fn the_model_field_spins_until_the_models_are_in() {
        let mut modal = ai_modal(with_local());
        modal.open_connection("local".into());
        assert!(modal.models_loading);
        let frames = termide_config::constants::SPINNER_FRAMES;
        let value = modal.connection_value(MODEL);
        assert!(value.ends_with(" qwen"), "{value}");
        assert!(
            frames.iter().any(|frame| value.starts_with(frame)),
            "{value}"
        );
        // An empty list ends the wait as well: the endpoint could not list.
        modal.set_model_options(Vec::new());
        assert!(!modal.models_loading);
        assert_eq!(modal.connection_value(MODEL), "qwen");
    }

    /// A CLI agent's reasoning level lists its model's levels, falls back to
    /// the agent's own when the model changes to one without it, and goes
    /// with a change of agent.
    #[test]
    fn a_cli_agents_reasoning_level_follows_its_model() {
        let mut modal = ai_modal(with_local());
        modal.open_connection("local".into());
        assert!(!modal.content_rows().contains(&ContentRow::Field(REASONING)));
        modal.apply_connection_enum(PROVIDER, "claude_code");
        let name = modal.open_connection_name().unwrap().to_string();
        assert!(modal.content_rows().contains(&ContentRow::Field(REASONING)));
        modal.set_reasoning_options(vec![
            ("default".into(), "Default".into()),
            ("low".into(), "Low".into()),
            ("max".into(), "Max".into()),
        ]);
        let options = modal.connection_enum_options(REASONING).unwrap();
        assert_eq!(options.values, ["", "low", "max"]);
        assert_eq!(options.current, Some(0));
        modal.apply_connection_enum(REASONING, "max");
        assert_eq!(modal.config.ai.connections[&name].reasoning, "max");
        // Behind the spinner of the models list still on its way.
        assert!(modal.connection_value(REASONING).ends_with(" Max"));
        // A model without `max` leaves the level to the agent.
        modal.apply_connection_enum(MODEL, "haiku");
        modal.set_reasoning_options(vec![("low".into(), "Low".into())]);
        assert_eq!(modal.config.ai.connections[&name].reasoning, "");
        // A list that came back empty keeps the level.
        modal.apply_connection_enum(REASONING, "low");
        modal.apply_connection_enum(MODEL, "opus");
        modal.set_reasoning_options(Vec::new());
        assert_eq!(modal.config.ai.connections[&name].reasoning, "low");
        // Another agent names its levels its own way.
        modal.apply_connection_enum(PROVIDER, "codex");
        let name = modal.open_connection_name().unwrap().to_string();
        assert_eq!(modal.config.ai.connections[&name].reasoning, "");
    }

    #[test]
    fn a_cli_agents_window_is_limited_where_it_has_a_setting_for_it() {
        let mut modal = ai_modal(with_local());
        modal.open_connection("local".into());
        // An endpoint has its fallback window, not a limit.
        assert!(!modal
            .content_rows()
            .contains(&ContentRow::Field(CONTEXT_LIMIT)));
        modal.apply_connection_enum(PROVIDER, "codex");
        let name = modal.open_connection_name().unwrap().to_string();
        let rows = modal.content_rows();
        assert!(rows.contains(&ContentRow::Field(CONTEXT_LIMIT)));
        assert!(!rows.contains(&ContentRow::Field(CONTEXT_WINDOW)));
        assert_eq!(
            modal.connection_value(CONTEXT_LIMIT),
            i18n::t().settings_value_auto()
        );
        edit(&mut modal, CONTEXT_LIMIT, "64000");
        assert_eq!(
            modal.config.ai.connections[&name].context_window_limit,
            Some(64_000)
        );
        // Claude Code takes no less than its least: the limit goes with the
        // switch, and a smaller one typed is refused with the reason.
        modal.apply_connection_enum(PROVIDER, "claude_code");
        let name = modal.open_connection_name().unwrap().to_string();
        assert_eq!(
            modal.config.ai.connections[&name].context_window_limit,
            None
        );
        edit(&mut modal, CONTEXT_LIMIT, "50000");
        assert_eq!(
            modal.config.ai.connections[&name].context_window_limit,
            None
        );
        let error = modal.connection_edit.as_ref().unwrap().error.clone();
        assert_eq!(error.map(|(field, _)| field), Some(CONTEXT_LIMIT));
        assert!(screen(&mut modal)
            .iter()
            .any(|line| line.contains("100000")));
        edit(&mut modal, CONTEXT_LIMIT, "150000");
        assert_eq!(
            modal.config.ai.connections[&name].context_window_limit,
            Some(150_000)
        );
        assert!(modal.connection_edit.as_ref().unwrap().error.is_none());
        // Emptied, it is the agent's own again.
        edit(&mut modal, CONTEXT_LIMIT, "");
        assert_eq!(
            modal.config.ai.connections[&name].context_window_limit,
            None
        );
        // Gemini CLI has no setting for it.
        modal.apply_connection_enum(PROVIDER, "gemini_cli");
        assert!(!modal
            .content_rows()
            .contains(&ContentRow::Field(CONTEXT_LIMIT)));
    }

    #[test]
    fn the_page_buttons_go_back_or_delete_by_key_and_by_click() {
        let [back, delete] = connection_buttons();
        let mut modal = ai_modal(with_local());
        modal.open_connection("local".into());
        let shown = screen(&mut modal);
        let y = shown.iter().position(|row| row.contains(&back)).unwrap();
        assert!(shown[y].contains(&delete), "side by side: {}", shown[y]);
        let click = |column: usize| MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: column as u16,
            row: y as u16,
            modifiers: KeyModifiers::NONE,
        };
        let column_of = |row: &str, label: &str| row[..row.find(label).unwrap()].chars().count();

        // The gap between them does nothing; the back button leaves the page.
        let gap = column_of(&shown[y], &delete) - 1;
        modal.handle_mouse(click(gap), Rect::default()).unwrap();
        assert!(modal.connection_edit.is_some());
        modal
            .handle_mouse(click(column_of(&shown[y], &back) + 1), Rect::default())
            .unwrap();
        assert!(modal.connection_edit.is_none());
        assert_eq!(modal.current_row(), Some(ContentRow::Connection(0)));

        // From the keyboard the row starts on the back button.
        modal.open_connection("local".into());
        focus(&mut modal, ContentRow::ConnectionButtons);
        press(&mut modal, KeyCode::Enter);
        assert!(modal.connection_edit.is_none());
        assert!(modal.config.ai.connections.contains_key("local"));

        // A click on delete removes it.
        modal.open_connection("local".into());
        let shown = screen(&mut modal);
        modal
            .handle_mouse(click(column_of(&shown[y], &delete) + 1), Rect::default())
            .unwrap();
        assert!(modal.config.ai.connections.is_empty());
    }

    #[test]
    fn a_text_field_edits_with_selection_by_key_and_mouse() {
        let mut modal = ai_modal(with_local());
        modal.open_connection("local".into());
        focus(&mut modal, ContentRow::Field(BASE_URL));
        press(&mut modal, KeyCode::Enter);
        assert!(modal.editing);
        assert_eq!(modal.edit_input.text(), Connection::default().base_url);
        // Shift+Home selects back to the start; typing replaces the selection.
        let shift =
            |code| termide_core::KeyChord::identity(KeyEvent::new(code, KeyModifiers::SHIFT));
        modal.handle_key(shift(KeyCode::Home)).unwrap();
        type_text(&mut modal, "http://x/v1");
        assert_eq!(modal.edit_input.text(), "http://x/v1");

        // A press on the field places the cursor, a drag selects.
        let shown = screen(&mut modal);
        let area = modal.edit_area.expect("drawn as an input field");
        assert!(shown[area.y as usize].contains("http://x/v1"));
        let at = |kind, column: u16| MouseEvent {
            kind,
            column,
            row: area.y,
            modifiers: KeyModifiers::NONE,
        };
        let down = at(MouseEventKind::Down(MouseButton::Left), area.x + 7);
        modal.handle_mouse(down, Rect::default()).unwrap();
        assert_eq!(modal.edit_input.cursor_pos(), 7);
        let drag = at(MouseEventKind::Drag(MouseButton::Left), area.x + 8);
        modal.handle_mouse(drag, Rect::default()).unwrap();
        assert_eq!(modal.edit_input.selected_text(), Some("x"));
        type_text(&mut modal, "host");
        press(&mut modal, KeyCode::Enter);

        // A double click on a field selects the word under it, the first
        // click being the one that opens it for editing.
        let name_y = screen(&mut modal)
            .iter()
            .position(|row| row.contains(i18n::t().settings_ai_connection_name()))
            .unwrap() as u16;
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: area.x + 1,
            row: name_y,
            modifiers: KeyModifiers::NONE,
        };
        modal.handle_mouse(click, Rect::default()).unwrap();
        assert!(modal.editing);
        screen(&mut modal);
        modal.handle_mouse(click, Rect::default()).unwrap();
        assert_eq!(modal.edit_input.selected_text(), Some("local"));
        press(&mut modal, KeyCode::Esc);
        assert_eq!(
            modal.config.ai.connections["local"].base_url,
            "http://host/v1"
        );

        // A number field keeps digits, pasted ones too.
        focus(&mut modal, ContentRow::Field(CONTEXT_WINDOW));
        press(&mut modal, KeyCode::Enter);
        assert!(modal.handle_paste("64 000 tokens"));
        type_text(&mut modal, "x");
        press(&mut modal, KeyCode::Enter);
        assert_eq!(
            modal.config.ai.connections["local"].context_window_fallback,
            Some(64_000)
        );
    }

    #[test]
    fn a_cli_agents_page_says_what_it_runs_differently() {
        let mut config = with_local();
        config.ai.connections.insert(
            "claude".into(),
            Connection {
                provider: "claude_code".into(),
                ..Connection::default()
            },
        );
        let mut modal = ai_modal(config);
        modal.open_connection("claude".into());
        let hint = i18n::t().settings_ai_connection_hint_claude_code();
        let first_words: String = hint
            .split_whitespace()
            .take(4)
            .collect::<Vec<_>>()
            .join(" ");
        let shown = screen(&mut modal);
        let buttons = shown
            .iter()
            .position(|row| row.contains(&connection_buttons()[0]))
            .unwrap();
        let hint_row = shown
            .iter()
            .position(|row| row.contains(&first_words))
            .unwrap_or_else(|| panic!("no hint: {shown:?}"));
        assert!(hint_row > buttons, "under the buttons");
        // An endpoint termide runs whole has none.
        modal.open_connection("local".into());
        assert!(modal.connection_hint().is_none());
    }

    #[test]
    fn subagents_run_on_a_connection_chosen_on_the_page() {
        let mut config = with_local();
        for (name, provider) in [
            ("claude", "claude_code"),
            ("codex", "codex"),
            ("cloud", "openai_compatible"),
        ] {
            config.ai.connections.insert(
                name.into(),
                Connection {
                    provider: provider.into(),
                    ..Connection::default()
                },
            );
        }
        let mut modal = ai_modal(config);
        modal.open_connection("codex".into());
        // Codex keeps tools of its own: left empty it runs none, and its
        // choices are the connections that run them — no Codex, Claude Code
        // too.
        assert!(modal.content_rows().contains(&ContentRow::Field(SUBAGENTS)));
        assert_eq!(
            modal.connection_value(SUBAGENTS),
            i18n::t().settings_value_none()
        );
        let options = modal.connection_enum_options(SUBAGENTS).unwrap();
        assert_eq!(options.values, ["", "claude", "cloud", "local"]);
        assert_eq!(options.current, Some(0));
        modal.apply_connection_enum(SUBAGENTS, "local");
        assert_eq!(
            modal.config.ai.connections["codex"].subagents.connection,
            "local"
        );
        modal.cycle_connection_field(SUBAGENTS, false);
        assert_eq!(
            modal.config.ai.connections["codex"].subagents.connection,
            "cloud"
        );

        // Claude Code and a model connection run their own when left empty,
        // by default, and may name themselves to.
        let t = i18n::t();
        for own in ["claude", "local"] {
            modal.open_connection(own.into());
            assert_eq!(
                modal.connection_value(SUBAGENTS),
                t.settings_value_default_fmt(t.settings_ai_connection_subagents_own()),
                "{own}"
            );
            let options = modal.connection_enum_options(SUBAGENTS).unwrap();
            assert!(options.values.iter().any(|v| v == own), "{own}");
        }
        // The choice follows a rename, and goes with a deletion or a switch
        // to Codex; a switch to Claude Code keeps it.
        modal.open_connection("cloud".into());
        edit(&mut modal, NAME, "hosted");
        assert_eq!(
            modal.config.ai.connections["codex"].subagents.connection,
            "hosted"
        );
        modal.apply_connection_enum(PROVIDER, "claude_code");
        assert_eq!(
            modal.config.ai.connections["codex"].subagents.connection,
            "hosted"
        );
        modal.apply_connection_enum(PROVIDER, "gemini_cli");
        assert!(modal.config.ai.connections["codex"].subagents.is_unset());
        modal.open_connection("codex".into());
        modal.apply_connection_enum(SUBAGENTS, "local");
        modal.delete_connection("local");
        assert!(modal.config.ai.connections["codex"].subagents.is_unset());
    }

    /// A model the file names with the connection shows on the page, and
    /// goes when another connection is picked: it was one of the first's.
    #[test]
    fn a_side_models_model_shows_and_goes_with_its_connection() {
        let mut config = with_local();
        config
            .ai
            .connections
            .insert("cloud".into(), Connection::default());
        config.ai.connections.get_mut("local").unwrap().reviewer = SideModel {
            connection: "cloud".into(),
            model: "small".into(),
        };
        let mut modal = ai_modal(config);
        modal.open_connection("local".into());
        assert_eq!(modal.connection_value(REVIEWER), "cloud · small");
        modal.apply_connection_enum(REVIEWER, "cloud");
        assert_eq!(modal.config.ai.connections["local"].reviewer.model, "small");
        modal.apply_connection_enum(REVIEWER, "local");
        assert_eq!(
            modal.config.ai.connections["local"].reviewer,
            SideModel::from("local")
        );
    }

    /// The page names the model of the reviewer and of the subagents too:
    /// typed on a side left to the default, it goes with the connection the
    /// default showed; the default entry of the dropdown drops both.
    #[test]
    fn the_page_names_the_model_of_its_reviewer_and_subagents() {
        let mut config = with_local();
        config
            .ai
            .connections
            .insert("cloud".into(), Connection::default());
        config.ai.auto_reviewer = SideModel {
            connection: "cloud".into(),
            model: "haiku".into(),
        };
        let mut modal = ai_modal(config);
        modal.open_connection("local".into());
        let t = i18n::t();
        assert!(modal
            .content_rows()
            .contains(&ContentRow::Field(REVIEWER_MODEL)));
        assert!(modal
            .content_rows()
            .contains(&ContentRow::Field(SUBAGENTS_MODEL)));
        assert_eq!(
            modal.connection_value(SUBAGENTS_MODEL),
            t.settings_value_default_fmt(t.settings_agent_auto_reviewer_model_default())
        );

        edit(&mut modal, REVIEWER_MODEL, "sonnet");
        let reviewer = &modal.config.ai.connections["local"].reviewer;
        assert_eq!(
            (reviewer.connection.as_str(), reviewer.model.as_str()),
            ("cloud", "sonnet")
        );
        assert_eq!(modal.connection_value(REVIEWER), "cloud · sonnet");
        assert_eq!(modal.connection_value(REVIEWER_MODEL), "sonnet");
        // Cleared, the connection stays, on its own model.
        edit(&mut modal, REVIEWER_MODEL, "");
        assert_eq!(
            modal.config.ai.connections["local"].reviewer,
            SideModel::from("cloud")
        );
        assert_eq!(
            modal.connection_value(REVIEWER_MODEL),
            t.settings_agent_auto_reviewer_model_default()
        );
        // The default entry leaves it all to `[ai.auto_reviewer]` again.
        edit(&mut modal, REVIEWER_MODEL, "sonnet");
        modal.apply_connection_enum(REVIEWER, "");
        assert!(modal.config.ai.connections["local"].reviewer.is_unset());

        // Subagents on the default, the session's connection, take a model
        // of their own there.
        edit(&mut modal, SUBAGENTS_MODEL, "small");
        let subagents = &modal.config.ai.connections["local"].subagents;
        assert_eq!(
            (subagents.connection.as_str(), subagents.model.as_str()),
            ("", "small")
        );
        assert_eq!(
            modal.connection_value(SUBAGENTS),
            format!("{} · small", t.settings_ai_connection_subagents_own())
        );
        assert_eq!(
            modal.connection_enum_options(SUBAGENTS).unwrap().current,
            None
        );
    }

    #[test]
    fn a_connection_names_its_reviewer_or_leaves_it_to_the_default() {
        let mut config = with_local();
        config.ai.connections.insert(
            "claude".into(),
            Connection {
                provider: "claude_code".into(),
                ..Connection::default()
            },
        );
        config.ai.auto_reviewer.connection = "claude".into();
        config.ai.auto_reviewer.model = "haiku".into();
        let mut modal = ai_modal(config);
        modal.open_connection("local".into());
        let t = i18n::t();
        // Left empty, it says what the default is, model and all.
        assert_eq!(
            modal.connection_value(REVIEWER),
            t.settings_value_default_fmt("claude · haiku")
        );
        assert_eq!(
            modal.connection_value(REVIEWER_MODEL),
            t.settings_value_default_fmt("haiku")
        );
        let options = modal.connection_enum_options(REVIEWER).unwrap();
        assert_eq!(options.values, ["", "claude", "local"]);
        modal.apply_connection_enum(REVIEWER, "local");
        assert_eq!(
            modal.config.ai.connections["local"].reviewer.connection,
            "local"
        );
        modal.cycle_connection_field(REVIEWER, false);
        assert_eq!(
            modal.config.ai.connections["local"].reviewer.connection,
            "claude"
        );
        // A CLI agent's page has it too: termide reviews its calls in `auto`.
        modal.open_connection("claude".into());
        assert!(modal.content_rows().contains(&ContentRow::Field(REVIEWER)));
        // Renamed, the reviewer is followed, the default's too; deleted, the
        // connections' fall to the default, and the default to the session.
        edit(&mut modal, NAME, "cc");
        assert_eq!(
            modal.config.ai.connections["local"].reviewer.connection,
            "cc"
        );
        assert_eq!(modal.config.ai.auto_reviewer.connection, "cc");
        assert_eq!(modal.config.ai.auto_reviewer.model, "haiku");
        modal.delete_connection("cc");
        assert!(modal.config.ai.connections["local"].reviewer.is_unset());
        assert!(modal.config.ai.auto_reviewer.connection.is_empty());
        assert!(modal.config.ai.auto_reviewer.model.is_empty());
        modal.open_connection("local".into());
        assert_eq!(
            modal.connection_value(REVIEWER),
            t.settings_value_default_fmt(t.settings_agent_auto_reviewer_session())
        );
    }

    #[test]
    fn the_request_limit_is_typed_for_an_endpoint_only() {
        let mut modal = ai_modal(with_local());
        modal.open_connection("local".into());
        assert_eq!(
            modal.connection_value(MAX_REQUESTS),
            i18n::t().settings_value_no_limit()
        );
        edit(&mut modal, MAX_REQUESTS, "2");
        assert_eq!(
            modal.config.ai.connections["local"].max_concurrent_requests,
            2
        );
        assert_eq!(modal.connection_value(MAX_REQUESTS), "2");
        // A CLI agent sends its requests itself: the field and the value go.
        modal.apply_connection_enum(PROVIDER, "claude_code");
        let name = modal.open_connection_name().unwrap().to_string();
        assert_eq!(
            modal.config.ai.connections[&name].max_concurrent_requests,
            0
        );
        assert!(!modal
            .content_rows()
            .contains(&ContentRow::Field(MAX_REQUESTS)));
    }

    #[test]
    fn the_reasoning_budget_is_typed_for_an_endpoint_only() {
        let mut modal = ai_modal(with_local());
        modal.open_connection("local".into());
        assert_eq!(
            modal.connection_value(REASONING_BUDGET),
            i18n::t().settings_value_no_limit()
        );
        edit(&mut modal, REASONING_BUDGET, "12000");
        assert_eq!(
            modal.config.ai.connections["local"].reasoning_budget,
            12_000
        );
        assert_eq!(modal.connection_value(REASONING_BUDGET), "12000");
        // A CLI agent reasons in its own loop: the field and the value go.
        modal.apply_connection_enum(PROVIDER, "claude_code");
        let name = modal.open_connection_name().unwrap().to_string();
        assert_eq!(modal.config.ai.connections[&name].reasoning_budget, 0);
        assert!(!modal
            .content_rows()
            .contains(&ContentRow::Field(REASONING_BUDGET)));
    }

    #[test]
    fn every_page_field_is_shown_for_an_endpoint() {
        let mut modal = ai_modal(with_local());
        modal.open_connection("local".into());
        let rows = modal.content_rows();
        // But a CLI agent's window limit and reasoning level, and the identification switch: that
        // one shows only for an endpoint that files usage by app, and `local`
        // keeps no such breakdown (see the switch's own test).
        for index in (0..connection_fields().len())
            .filter(|i| *i != CONTEXT_LIMIT && *i != APP_ATTRIBUTION && *i != REASONING)
        {
            assert!(rows.contains(&ContentRow::Field(index)), "field {index}");
        }
        // The sidebar leaves the page.
        modal.preview_sidebar_row(crate::settings::SidebarRow::Leaf(SettingsTab::General));
        assert!(modal.connection_edit.is_none());
    }

    /// The changes asked, with each key shown as the test can compare it.
    fn key_changes(modal: &mut SettingsModal) -> Vec<String> {
        modal
            .take_api_key_changes()
            .into_iter()
            .map(|change| match change {
                ApiKeyChange::Store {
                    connection,
                    key,
                    from_env,
                } => format!("store {connection} {} {from_env}", key.expose()),
                ApiKeyChange::Remove { connection } => format!("remove {connection}"),
                ApiKeyChange::Rename { from, to } => format!("rename {from} {to}"),
            })
            .collect()
    }

    /// Choose `value` in the API key dropdown, as Enter on it does.
    fn choose_api_key(modal: &mut SettingsModal, value: &str) {
        focus(modal, ContentRow::Field(API_KEY));
        modal.open_enum_picker(API_KEY);
        let options = modal.connection_enum_options(API_KEY).unwrap();
        let at = options
            .values
            .iter()
            .position(|v| v == value)
            .unwrap_or_else(|| panic!("{value:?} is not offered"));
        modal.enum_picker.as_mut().unwrap().cursor = at;
        modal.commit_enum_picker();
    }

    #[test]
    fn a_typed_api_key_goes_to_the_vault_masked_and_never_to_the_config() {
        let mut modal = ai_modal(with_local());
        modal.open_connection("local".into());
        assert_eq!(
            modal.connection_value(API_KEY),
            i18n::t().settings_api_key_not_stored()
        );
        // Nothing to remove yet.
        let options = modal.connection_enum_options(API_KEY).unwrap();
        assert_eq!(options.values, ["", API_KEY_ENTER]);
        modal.take_save_request();

        choose_api_key(&mut modal, API_KEY_ENTER);
        assert!(modal.editing);
        assert_eq!(modal.edit_input.text(), "");
        type_text(&mut modal, "sk-secret");
        assert!(!screen(&mut modal)
            .iter()
            .any(|line| line.contains("sk-secret")));
        assert!(screen(&mut modal)
            .iter()
            .any(|line| line.contains("*********")));
        press(&mut modal, KeyCode::Enter);

        assert!(!modal.editing);
        assert_eq!(modal.edit_input.text(), "");
        assert_eq!(key_changes(&mut modal), ["store local sk-secret false"]);
        assert!(
            modal.take_save_request().is_none(),
            "the config is untouched"
        );
        assert!(modal.config.ai.connections["local"].api_key_env.is_empty());
        assert_eq!(
            modal.connection_value(API_KEY),
            i18n::t().settings_api_key_stored()
        );
        // The models may list with the key.
        assert!(modal.take_model_fetch_request().is_some());

        // Stored, it can be replaced or removed.
        let options = modal.connection_enum_options(API_KEY).unwrap();
        assert_eq!(options.values, ["", API_KEY_ENTER, API_KEY_REMOVE]);
        assert_eq!(options.labels[1], i18n::t().settings_api_key_replace());
        choose_api_key(&mut modal, API_KEY_REMOVE);
        assert_eq!(key_changes(&mut modal), ["remove local"]);
        assert_eq!(
            modal.connection_value(API_KEY),
            i18n::t().settings_api_key_not_stored()
        );

        // Esc drops what was typed.
        choose_api_key(&mut modal, API_KEY_ENTER);
        type_text(&mut modal, "half");
        press(&mut modal, KeyCode::Esc);
        assert_eq!(modal.edit_input.text(), "");
        assert!(key_changes(&mut modal).is_empty());
    }

    #[test]
    fn a_key_pasted_as_the_variable_is_hidden_flagged_and_moved() {
        let mut config = with_local();
        config.ai.connections.get_mut("local").unwrap().api_key_env = "sk-or-v1-abc".into();
        let mut modal = ai_modal(config);
        modal.open_connection("local".into());
        assert_eq!(modal.connection_value(API_KEY_ENV), "********");
        assert!(modal.connection_warning(API_KEY_ENV).is_some());
        assert!(modal.connection_warning(API_KEY).is_none());
        let lines = screen(&mut modal);
        assert!(!lines.iter().any(|line| line.contains("sk-or-v1")));

        choose_api_key(&mut modal, API_KEY_MOVE_ENV);
        assert_eq!(key_changes(&mut modal), ["store local sk-or-v1-abc true"]);
        // The field is cleared only once the app stored the key.
        assert_eq!(
            modal.config.ai.connections["local"].api_key_env,
            "sk-or-v1-abc"
        );
        modal.take_save_request();
        modal.forget_api_key_env("local");
        assert!(modal.config.ai.connections["local"].api_key_env.is_empty());
        assert!(modal.take_save_request().is_some());
        assert!(modal.connection_warning(API_KEY_ENV).is_none());

        // A variable's name is left alone.
        modal.apply_connection_text(API_KEY_ENV, "OPENROUTER_API_KEY");
        modal.forget_api_key_env("local");
        assert_eq!(
            modal.config.ai.connections["local"].api_key_env,
            "OPENROUTER_API_KEY"
        );
        let options = modal.connection_enum_options(API_KEY).unwrap();
        assert!(!options.values.iter().any(|v| v == API_KEY_MOVE_ENV));
    }

    #[test]
    fn the_api_key_follows_a_rename_and_goes_with_a_delete() {
        let mut modal = ai_modal(with_local());
        modal.set_stored_api_keys(["local".to_string()].into());
        modal.open_connection("local".into());
        edit(&mut modal, NAME, "remote");
        assert_eq!(key_changes(&mut modal), ["rename local remote"]);
        assert_eq!(
            modal.connection_value(API_KEY),
            i18n::t().settings_api_key_stored()
        );
        modal.delete_connection("remote");
        assert_eq!(key_changes(&mut modal), ["remove remote"]);
    }

    #[test]
    fn a_cli_agent_has_no_api_key_row() {
        let mut modal = ai_modal(with_local());
        modal.open_connection("local".into());
        assert!(modal.content_rows().contains(&ContentRow::Field(API_KEY)));
        modal.apply_connection_enum(PROVIDER, "claude_code");
        assert!(!modal.content_rows().contains(&ContentRow::Field(API_KEY)));
    }
}
