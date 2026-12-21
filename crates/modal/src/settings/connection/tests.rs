use super::*;
use crate::{Modal, ModalResult};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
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
    if is_model_field(field) {
        // Model fields open a dropdown; choose its typed-id escape first.
        let options = modal.connection_enum_options(field).unwrap();
        let sentinel = options
            .values
            .iter()
            .position(|value| value == MODEL_TYPE_SENTINEL)
            .unwrap();
        modal.enum_picker.as_mut().unwrap().cursor = sentinel;
        modal.commit_enum_picker();
    }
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
    assert!(modal.open_connection_name().is_none());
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
    assert!(modal.page_error().is_some());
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
    assert!(modal.page_error().is_none());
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
    assert!(modal.open_connection_name().is_none());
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
    focus(&mut modal, ContentRow::PageButtons);
    press(&mut modal, KeyCode::Right);
    press(&mut modal, KeyCode::Enter);
    assert!(modal.open_connection_name().is_none());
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
fn side_model_fields_offer_the_fetched_model_list() {
    let mut modal = ai_modal(with_local());
    modal.open_connection("local".into());
    modal.set_model_options(vec![
        ("a".into(), "a".into()),
        ("qwen".into(), "Qwen 3".into()),
    ]);

    for field in [SUBAGENTS_MODEL, REVIEWER_MODEL] {
        focus(&mut modal, ContentRow::Field(field));
        press(&mut modal, KeyCode::Enter);
        let picker = modal.enum_picker.as_ref().expect("the model dropdown");
        assert_eq!(picker.field_index, field);
        let options = modal.connection_enum_options(field).unwrap();
        assert_eq!(options.values, ["", "a", "qwen", MODEL_TYPE_SENTINEL]);
        modal.enum_picker.as_mut().unwrap().cursor = 1;
        modal.commit_enum_picker();
        let connection = &modal.config.ai.connections["local"];
        let model = if field == SUBAGENTS_MODEL {
            &connection.subagents.model
        } else {
            &connection.reviewer.model
        };
        assert_eq!(model, "a");
    }
}

#[test]
fn a_side_model_dropdown_fetches_its_own_connection() {
    let mut config = with_local();
    config.ai.connections.insert(
        "cloud".into(),
        Connection {
            model: "cloud-default".into(),
            ..Connection::default()
        },
    );
    config.ai.connections.get_mut("local").unwrap().reviewer = SideModel {
        connection: "cloud".into(),
        model: "small".into(),
    };
    let mut modal = ai_modal(config);
    modal.open_connection("local".into());
    focus(&mut modal, ContentRow::Field(REVIEWER_MODEL));
    press(&mut modal, KeyCode::Enter);

    // Opening the side model field replaces the open connection's request
    // with the reviewer's connection, not the other way around.
    let (name, asked) = modal.take_model_fetch_request().expect("a fetch request");
    assert_eq!(name, "cloud");
    assert_eq!(asked.model, "cloud-default");
    modal.set_model_options(vec![
        ("cloud-small".into(), "Cloud Small".into()),
        ("cloud-large".into(), "Cloud Large".into()),
    ]);
    let options = modal.connection_enum_options(REVIEWER_MODEL).unwrap();
    assert!(options.values.iter().any(|value| value == "cloud-small"));
    assert!(!options.values.iter().any(|value| value == "qwen"));
    modal.enum_picker.as_mut().unwrap().cursor = options
        .values
        .iter()
        .position(|value| value == "cloud-small")
        .unwrap();
    modal.commit_enum_picker();
    assert_eq!(
        modal.config.ai.connections["local"].reviewer.model,
        "cloud-small"
    );
}

#[test]
fn the_model_dropdown_adds_the_id_only_where_a_name_repeats() {
    let mut modal = ai_modal(with_local());
    modal.open_connection("local".into());
    modal.set_model_options(vec![
        ("qwen".into(), "Qwen".into()),
        ("qwen-large".into(), "Qwen".into()),
        ("glm".into(), "GLM".into()),
        ("bare".into(), "bare".into()),
    ]);
    let options = modal.connection_enum_options(MODEL).unwrap();
    assert_eq!(
        options.labels[1..5],
        ["Qwen · qwen", "Qwen · qwen-large", "GLM", "bare"]
    );
    // The field shows the stored model as its dropdown row does.
    assert_eq!(modal.connection_value(MODEL), "Qwen · qwen");
    assert_eq!(modal.config.ai.connections["local"].model, "qwen");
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
    let error = modal.page_error().cloned();
    assert_eq!(error.map(|(field, _)| field), Some(CONTEXT_LIMIT));
    assert!(screen(&mut modal)
        .iter()
        .any(|line| line.contains("100000")));
    edit(&mut modal, CONTEXT_LIMIT, "150000");
    assert_eq!(
        modal.config.ai.connections[&name].context_window_limit,
        Some(150_000)
    );
    assert!(modal.page_error().is_none());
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
    let [back, delete] = PageKind::Connection { auto_named: false }.buttons();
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
    assert!(modal.open_connection_name().is_some());
    modal
        .handle_mouse(click(column_of(&shown[y], &back) + 1), Rect::default())
        .unwrap();
    assert!(modal.open_connection_name().is_none());
    assert_eq!(modal.current_row(), Some(ContentRow::Connection(0)));

    // From the keyboard the row starts on the back button.
    modal.open_connection("local".into());
    focus(&mut modal, ContentRow::PageButtons);
    press(&mut modal, KeyCode::Enter);
    assert!(modal.open_connection_name().is_none());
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
    let shift = |code| termide_core::KeyChord::identity(KeyEvent::new(code, KeyModifiers::SHIFT));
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
        .position(|row| row.contains(&PageKind::Connection { auto_named: false }.buttons()[0]))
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
    assert!(modal.open_connection_name().is_none());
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

/// An agent's route follows its connection's rename, and goes with
/// the connection, its model and level with it.
#[test]
fn an_agents_route_follows_a_rename_and_goes_with_a_delete() {
    let mut config = with_local();
    config.ai.agents.insert(
        "scout".into(),
        termide_config::AgentRoute {
            connection: "local".into(),
            model: "qwen".into(),
            reasoning: "low".into(),
        },
    );
    let mut modal = ai_modal(config);
    modal.open_connection("local".into());
    edit(&mut modal, NAME, "remote");
    let route = &modal.config.ai.agents["scout"];
    assert_eq!(
        (route.connection.as_str(), route.model.as_str()),
        ("remote", "qwen")
    );
    modal.delete_connection("remote");
    assert!(modal.config.ai.agents.is_empty());
}

#[test]
fn a_cli_agent_has_no_api_key_row() {
    let mut modal = ai_modal(with_local());
    modal.open_connection("local".into());
    assert!(modal.content_rows().contains(&ContentRow::Field(API_KEY)));
    modal.apply_connection_enum(PROVIDER, "claude_code");
    assert!(!modal.content_rows().contains(&ContentRow::Field(API_KEY)));
}
