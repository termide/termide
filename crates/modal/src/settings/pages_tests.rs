//! What the three sub-pages — a connection's, an LSP server's, a
//! debugger's — share, driven through the keyboard as the user does: how
//! each opens and closes, steps and presses its buttons, edits a field, and
//! what its second button does (deletes, or for a debugger resets).

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{buffer::Buffer, layout::Rect};
use termide_config::{Config, Connection, DebuggerSettings, LspServerSettings};

use super::fields::ContentRow;
use super::{FocusArea, SettingsModal, SettingsTab, SidebarRow};
use crate::Modal;

/// The page's buttons, left to right.
const BACK: usize = 0;
const DELETE: usize = 1;

fn config() -> Config {
    let mut config = Config::default();
    for name in ["alpha", "beta"] {
        config.ai.connections.insert(
            name.into(),
            Connection {
                model: format!("{name}-model"),
                ..Connection::default()
            },
        );
    }
    config.ai.connection = "alpha".into();
    config.lsp.servers.clear();
    for (language, command) in [("go", "gopls"), ("rust", "rust-analyzer")] {
        config.lsp.servers.insert(
            language.into(),
            LspServerSettings {
                command: command.into(),
                args: Vec::new(),
                root_markers: Vec::new(),
            },
        );
    }
    config.debug.debuggers.insert(
        "gdb".into(),
        DebuggerSettings {
            command: Some("/usr/bin/gdb".into()),
            args: None,
        },
    );
    config
}

fn modal(tab: SettingsTab) -> SettingsModal {
    let config = config();
    let mut modal = SettingsModal::new(config.clone(), config, false);
    modal.preview_sidebar_row(SidebarRow::Leaf(tab));
    modal.focus = FocusArea::Content;
    modal
}

fn press(modal: &mut SettingsModal, code: KeyCode) {
    let chord = termide_core::KeyChord::identity(KeyEvent::new(code, KeyModifiers::NONE));
    modal.handle_key(chord).unwrap();
}

fn focus(modal: &mut SettingsModal, row: ContentRow) {
    modal.field_cursor = modal
        .content_rows()
        .iter()
        .position(|r| *r == row)
        .unwrap_or_else(|| panic!("{row:?} is not listed"));
}

/// The buttons row ends every page.
fn focus_buttons(modal: &mut SettingsModal) {
    modal.field_cursor = modal.last_selectable_row();
}

fn chosen(modal: &SettingsModal) -> usize {
    modal.page_buttons().expect("a page is open").1
}

fn title(modal: &mut SettingsModal) -> String {
    let area = Rect::new(0, 0, 110, 40);
    let mut buf = Buffer::empty(area);
    modal.render(area, &mut buf, &termide_theme::Theme::default());
    (0..area.height)
        .map(|y| {
            (0..area.width)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
        })
        .find(|row| row.contains(" › "))
        .unwrap_or_default()
}

/// Type `text` over page field `field` and commit it.
fn edit(modal: &mut SettingsModal, field: usize, text: &str) {
    focus(modal, ContentRow::Field(field));
    press(modal, KeyCode::Enter);
    assert!(modal.editing, "field {field} opens for editing");
    modal.edit_input.set_text("");
    for c in text.chars() {
        press(modal, KeyCode::Char(c));
    }
    press(modal, KeyCode::Enter);
}

/// Each page: its tab, the list row that opens it and the name it opens.
fn pages() -> [(SettingsTab, ContentRow, &'static str); 3] {
    let gdb = super::debugger::DEBUGGERS
        .iter()
        .position(|d| *d == "gdb")
        .unwrap();
    [
        (SettingsTab::Ai, ContentRow::Connection(1), "beta"),
        (SettingsTab::Lsp, ContentRow::LspServer(1), "rust"),
        (SettingsTab::Debug, ContentRow::Debugger(gdb), "gdb"),
    ]
}

fn open_name(modal: &SettingsModal) -> Option<&str> {
    modal
        .open_connection_name()
        .or(modal.open_lsp_server_name())
        .or(modal.open_debugger_name())
}

#[test]
fn each_page_opens_from_its_row_and_names_what_it_has_open() {
    for (tab, row, name) in pages() {
        let mut modal = modal(tab);
        focus(&mut modal, row);
        press(&mut modal, KeyCode::Enter);
        assert_eq!(open_name(&modal), Some(name), "{tab:?}");
        assert_ne!(modal.field_tab(), tab, "{tab:?} shows its page");
        assert_eq!(chosen(&modal), BACK, "{tab:?}");
        assert!(modal.page_error().is_none(), "{tab:?}");
        assert_eq!(
            modal.field_cursor,
            modal.first_selectable_row(),
            "{tab:?} starts on its first field"
        );
        let shown = title(&mut modal);
        assert!(shown.contains(&format!("› {name}")), "{tab:?}: {shown}");
    }
}

#[test]
fn esc_and_backspace_go_back_to_the_row_it_was_opened_from() {
    for key in [KeyCode::Esc, KeyCode::Backspace] {
        for (tab, row, _) in pages() {
            let mut modal = modal(tab);
            focus(&mut modal, row);
            press(&mut modal, KeyCode::Enter);
            press(&mut modal, key);
            assert_eq!(open_name(&modal), None, "{tab:?} {key:?}");
            assert_eq!(modal.field_tab(), tab, "{tab:?} {key:?}");
            assert_eq!(modal.current_row(), Some(row), "{tab:?} {key:?}");
            assert_eq!(modal.focus, FocusArea::Content, "{tab:?} {key:?}");
        }
    }
}

#[test]
fn the_buttons_step_between_back_and_the_other_and_stop_at_the_ends() {
    for (tab, row, _) in pages() {
        let mut modal = modal(tab);
        focus(&mut modal, row);
        press(&mut modal, KeyCode::Enter);
        focus_buttons(&mut modal);
        press(&mut modal, KeyCode::Left);
        assert_eq!(chosen(&modal), BACK, "{tab:?}");
        press(&mut modal, KeyCode::Right);
        assert_eq!(chosen(&modal), DELETE, "{tab:?}");
        press(&mut modal, KeyCode::Right);
        assert_eq!(chosen(&modal), DELETE, "{tab:?}");
        press(&mut modal, KeyCode::Left);
        assert_eq!(chosen(&modal), BACK, "{tab:?}");
        // Back leaves the page as Esc does.
        press(&mut modal, KeyCode::Enter);
        assert_eq!(open_name(&modal), None, "{tab:?}");
        assert_eq!(modal.current_row(), Some(row), "{tab:?}");
        // Reopened, the page starts on Back again.
        press(&mut modal, KeyCode::Enter);
        assert_eq!(chosen(&modal), BACK, "{tab:?}");
    }
}

#[test]
fn a_page_field_edits_from_its_stored_text_and_applies_on_enter() {
    use super::{connection, debugger, lsp_server};
    let cases = [
        (connection::BASE_URL, "https://example/v1"),
        (lsp_server::COMMAND, "/opt/rust-analyzer"),
        (debugger::ARGS, "--nx --quiet"),
    ];
    for ((tab, row, _), (field, text)) in pages().into_iter().zip(cases) {
        let mut modal = modal(tab);
        focus(&mut modal, row);
        press(&mut modal, KeyCode::Enter);
        focus(&mut modal, ContentRow::Field(field));
        press(&mut modal, KeyCode::Enter);
        let before = modal.edit_input.text().to_string();
        press(&mut modal, KeyCode::Esc);
        assert!(!modal.editing, "{tab:?}");
        edit(&mut modal, field, text);
        assert!(!modal.editing, "{tab:?}");
        assert!(modal.save_pending, "{tab:?}");
        assert_eq!(modal.field_value(field), text, "{tab:?}");
        focus(&mut modal, ContentRow::Field(field));
        press(&mut modal, KeyCode::Enter);
        assert_eq!(modal.edit_input.text(), text, "{tab:?} was {before:?}");
    }
    let mut modal = modal(SettingsTab::Ai);
    modal.open_connection("beta".into());
    assert_eq!(modal.config.ai.connections["beta"].model, "beta-model");
    edit(&mut modal, connection::BASE_URL, "");
    assert_eq!(
        modal.config.ai.connections["beta"].base_url,
        Connection::default().base_url
    );
}

#[test]
fn a_refused_value_is_kept_on_the_page_until_one_is_taken() {
    use super::{connection, debugger, lsp_server};
    let cases = [
        (connection::NAME, "alpha", "gamma"),
        (lsp_server::LANGUAGE, "go", "zig"),
        (debugger::ARGS, "'open", "--nx"),
    ];
    for ((tab, row, name), (field, bad, good)) in pages().into_iter().zip(cases) {
        let mut modal = modal(tab);
        focus(&mut modal, row);
        press(&mut modal, KeyCode::Enter);
        edit(&mut modal, field, bad);
        assert_eq!(open_name(&modal), Some(name), "{tab:?}");
        assert_eq!(modal.page_error().map(|(f, _)| *f), Some(field), "{tab:?}");
        edit(&mut modal, field, good);
        assert!(modal.page_error().is_none(), "{tab:?}");
    }
}

#[test]
fn delete_on_a_connection_page_removes_it_and_goes_back_to_the_list() {
    let mut modal = modal(SettingsTab::Ai);
    focus(&mut modal, ContentRow::Connection(0));
    press(&mut modal, KeyCode::Enter);
    focus_buttons(&mut modal);
    press(&mut modal, KeyCode::Right);
    press(&mut modal, KeyCode::Enter);
    assert_eq!(open_name(&modal), None);
    assert_eq!(modal.field_tab(), SettingsTab::Ai);
    let names: Vec<_> = modal.config.ai.connections.keys().cloned().collect();
    assert_eq!(names, ["beta"]);
    assert_eq!(modal.config.ai.connection, "beta");
    assert!(modal.save_pending);
    let row = modal.current_row().unwrap();
    assert!(row.is_selectable(), "{row:?}");
}

#[test]
fn delete_on_a_server_page_removes_it_and_lands_on_the_one_in_its_place() {
    let mut modal = modal(SettingsTab::Lsp);
    focus(&mut modal, ContentRow::LspServer(0));
    press(&mut modal, KeyCode::Enter);
    assert_eq!(open_name(&modal), Some("go"));
    focus_buttons(&mut modal);
    press(&mut modal, KeyCode::Right);
    press(&mut modal, KeyCode::Enter);
    assert_eq!(open_name(&modal), None);
    assert_eq!(modal.lsp_server_keys, ["rust"]);
    assert_eq!(modal.current_row(), Some(ContentRow::LspServer(0)));
    // The last one gone, the cursor lands on the add row.
    press(&mut modal, KeyCode::Enter);
    focus_buttons(&mut modal);
    press(&mut modal, KeyCode::Right);
    press(&mut modal, KeyCode::Enter);
    assert!(modal.config.lsp.servers.is_empty());
    assert_eq!(modal.current_row(), Some(ContentRow::LspAddServer));
}

/// A debugger cannot be deleted: its second button resets it, and the page
/// stays open on the buttons.
#[test]
fn the_debugger_pages_second_button_resets_and_stays() {
    let mut modal = modal(SettingsTab::Debug);
    let (_, row, _) = pages()[2];
    focus(&mut modal, row);
    press(&mut modal, KeyCode::Enter);
    edit(&mut modal, super::debugger::ARGS, "'open");
    assert!(modal.page_error().is_some());
    modal.save_pending = false;
    focus_buttons(&mut modal);
    let buttons = modal.field_cursor;
    press(&mut modal, KeyCode::Right);
    press(&mut modal, KeyCode::Enter);
    assert_eq!(open_name(&modal), Some("gdb"));
    assert!(!modal.config.debug.debuggers.contains_key("gdb"));
    assert!(modal.page_error().is_none());
    assert!(modal.save_pending);
    assert_eq!(modal.field_cursor, buttons);
    assert_eq!(chosen(&modal), DELETE);
    // Nothing left to reset: nothing to save either.
    modal.save_pending = false;
    press(&mut modal, KeyCode::Enter);
    assert!(!modal.save_pending);
    assert_eq!(open_name(&modal), Some("gdb"));
}

#[test]
fn del_on_the_list_removes_a_connection_or_a_server_but_not_a_debugger() {
    let mut modal = modal(SettingsTab::Ai);
    focus(&mut modal, ContentRow::Connection(1));
    press(&mut modal, KeyCode::Delete);
    assert!(!modal.config.ai.connections.contains_key("beta"));

    let mut modal = self::modal(SettingsTab::Lsp);
    focus(&mut modal, ContentRow::LspServer(1));
    press(&mut modal, KeyCode::Delete);
    assert_eq!(modal.lsp_server_keys, ["go"]);
    assert_eq!(modal.current_row(), Some(ContentRow::LspServer(0)));

    let mut modal = self::modal(SettingsTab::Debug);
    let (_, row, _) = pages()[2];
    focus(&mut modal, row);
    press(&mut modal, KeyCode::Delete);
    assert!(modal.config.debug.debuggers.contains_key("gdb"));
    assert!(!modal.save_pending);
}

#[test]
fn another_tab_closes_the_open_page() {
    for (tab, row, _) in pages() {
        let mut modal = modal(tab);
        focus(&mut modal, row);
        press(&mut modal, KeyCode::Enter);
        modal.preview_sidebar_row(SidebarRow::Leaf(SettingsTab::General));
        modal.preview_sidebar_row(SidebarRow::Leaf(tab));
        assert_eq!(open_name(&modal), None, "{tab:?}");
        assert_eq!(modal.field_tab(), tab, "{tab:?}");
    }
}

/// Opening a page from another tab's list never shows through: a page
/// belongs to the tab it was opened from.
#[test]
fn a_page_shows_only_on_its_own_tab() {
    let mut modal = modal(SettingsTab::Lsp);
    modal.open_connection("alpha".into());
    assert_eq!(modal.field_tab(), SettingsTab::Lsp);
    assert_eq!(modal.open_connection_name(), Some("alpha"));
}

#[test]
fn an_added_server_or_connection_goes_back_kept_or_dropped() {
    // A connection added is kept, named after its provider.
    let mut modal = modal(SettingsTab::Ai);
    focus(&mut modal, ContentRow::ConnectionAdd);
    press(&mut modal, KeyCode::Enter);
    assert_eq!(open_name(&modal), Some("openai"));
    press(&mut modal, KeyCode::Esc);
    assert!(modal.config.ai.connections.contains_key("openai"));
    let index = modal
        .config
        .ai
        .connections
        .keys()
        .position(|k| k == "openai")
        .unwrap();
    assert_eq!(modal.current_row(), Some(ContentRow::Connection(index)));

    // A server added is dropped without a command, kept with one.
    let mut modal = self::modal(SettingsTab::Lsp);
    focus(&mut modal, ContentRow::LspAddServer);
    press(&mut modal, KeyCode::Enter);
    assert_eq!(open_name(&modal), Some("new"));
    focus_buttons(&mut modal);
    press(&mut modal, KeyCode::Enter);
    assert_eq!(modal.lsp_server_keys, ["go", "rust"]);
    assert_eq!(modal.current_row(), Some(ContentRow::LspAddServer));
    press(&mut modal, KeyCode::Enter);
    edit(&mut modal, super::lsp_server::COMMAND, "zls");
    press(&mut modal, KeyCode::Esc);
    assert_eq!(modal.lsp_server_keys, ["go", "new", "rust"]);
    assert_eq!(modal.current_row(), Some(ContentRow::LspServer(1)));
}
