//! The sub-pages a list row opens: an AI connection's, an LSP server's, a
//! debugger's. Each shows the fields of what it has open, then a row of two
//! buttons — back to the list, and deleting it (resetting, for a debugger).
//! What they share lives here; what each page shows and stores is its own
//! module's, reached through [`PageKind`].

use termide_i18n as i18n;
use unicode_width::UnicodeWidthStr;

use super::fields::ContentRow;
use super::{debugger, SettingsModal, SettingsTab};

/// The page's buttons, left to right.
pub(super) const BACK: usize = 0;
pub(super) const DELETE: usize = 1;

/// Blank columns between the page's buttons.
const BUTTON_GAP: usize = 2;

/// The column span of each of a page's two buttons, `labels` as drawn, on a
/// row starting at `x`.
pub(super) fn page_button_spans(labels: &[String; 2], x: usize) -> [(usize, usize); 2] {
    let [back, delete] = [labels[0].width(), labels[1].width()];
    let back = (x, x + back);
    let delete_x = back.1 + BUTTON_GAP;
    [back, (delete_x, delete_x + delete)]
}

/// Which page is open, with what only that page keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PageKind {
    /// An AI connection, opened from the AI tab. `auto_named`: named after
    /// its provider until the user names it, so choosing another provider
    /// renames it too.
    Connection { auto_named: bool },
    /// An LSP server, opened from the LSP tab. `added`: added from the list
    /// and not given a command yet — going back drops it, so an abandoned
    /// "add" leaves nothing behind.
    LspServer { added: bool },
    /// A debugger, opened from the Debug tab; its second button resets it.
    Debugger,
}

impl PageKind {
    /// The tab whose list opens the page.
    pub(super) fn list_tab(self) -> SettingsTab {
        match self {
            Self::Connection { .. } => SettingsTab::Ai,
            Self::LspServer { .. } => SettingsTab::Lsp,
            Self::Debugger => SettingsTab::Debug,
        }
    }

    /// The tab that names the page's fields.
    pub(super) fn tab(self) -> SettingsTab {
        match self {
            Self::Connection { .. } => SettingsTab::Connection,
            Self::LspServer { .. } => SettingsTab::LspServer,
            Self::Debugger => SettingsTab::DebuggerPage,
        }
    }

    /// The page's buttons as they are drawn, `[ label ]`, left to right.
    pub(super) fn buttons(self) -> [String; 2] {
        let t = i18n::t();
        let second = match self {
            Self::Connection { .. } => t.settings_ai_delete_connection(),
            Self::LspServer { .. } => t.settings_lsp_delete_server(),
            Self::Debugger => t.settings_debugger_reset(),
        };
        [
            format!("[ {} ]", t.settings_ai_connection_back()),
            format!("[ {second} ]"),
        ]
    }

    /// Whether field `index` is one a project may not set (see
    /// [`SettingsModal::is_global_only`]).
    pub(super) fn is_global_only(self, index: usize) -> bool {
        use super::{connection, lsp_server};
        match self {
            Self::Connection { .. } => {
                matches!(
                    index,
                    connection::BASE_URL
                        | connection::API_KEY_ENV
                        | connection::REVIEWER
                        | connection::REVIEWER_MODEL
                )
            }
            Self::LspServer { .. } => index == lsp_server::COMMAND || index == lsp_server::ARGS,
            Self::Debugger => index == debugger::COMMAND || index == debugger::ARGS,
        }
    }
}

/// The page, while one is open.
#[derive(Debug, Clone)]
pub(super) struct PageEdit {
    pub kind: PageKind,
    /// What it has open: the connection's name, the server's language or
    /// the debugger's name — its key in the config.
    pub key: String,
    /// Why the value typed last was refused, and the field it was typed in.
    pub error: Option<(usize, String)>,
    /// The button chosen on the buttons row: [`BACK`] or [`DELETE`].
    pub button: usize,
}

impl SettingsModal {
    /// The page the content shows: the one open, while its tab is active.
    pub(super) fn shown_page(&self) -> Option<&PageEdit> {
        self.page
            .as_ref()
            .filter(|page| page.kind.list_tab() == self.active_tab)
    }

    /// Which tab's fields the content shows: the open page's, the active
    /// tab's otherwise.
    pub(super) fn field_tab(&self) -> SettingsTab {
        self.shown_page()
            .map_or(self.active_tab, |page| page.kind.tab())
    }

    /// The page open on `tab`'s fields, if that is the page open.
    pub(super) fn open_page_mut(&mut self, tab: SettingsTab) -> Option<&mut PageEdit> {
        self.page.as_mut().filter(|page| page.kind.tab() == tab)
    }

    /// What the page open on `tab`'s fields has open.
    pub(super) fn open_page_key(&self, tab: SettingsTab) -> Option<&str> {
        self.page
            .as_ref()
            .filter(|page| page.kind.tab() == tab)
            .map(|page| page.key.as_str())
    }

    /// Open `key` on a page of `kind`, on its first field.
    pub(super) fn show_page(&mut self, kind: PageKind, key: String) {
        self.page = Some(PageEdit {
            kind,
            key,
            error: None,
            button: BACK,
        });
        self.enum_picker = None;
        self.editing = false;
        self.content_scroll = 0;
        self.field_cursor = self.first_selectable_row();
    }

    /// Back from the page to the list, on the row of what it had open.
    pub(super) fn close_page(&mut self) {
        let Some(page) = self.page.take() else {
            return;
        };
        self.enum_picker = None;
        self.editing = false;
        if page.kind == (PageKind::LspServer { added: true }) {
            self.drop_unused_server(&page.key);
        }
        // A server's add row stands in for one dropped.
        let fallback =
            matches!(page.kind, PageKind::LspServer { .. }).then_some(ContentRow::LspAddServer);
        let row = self.list_row(page.kind, &page.key);
        self.field_cursor = self.cursor_on(row.into_iter().chain(fallback));
    }

    /// The list row of `key`, a page of `kind` opens from.
    fn list_row(&self, kind: PageKind, key: &str) -> Option<ContentRow> {
        match kind {
            PageKind::Connection { .. } => self
                .config
                .ai
                .connections
                .keys()
                .position(|name| name == key)
                .map(ContentRow::Connection),
            PageKind::LspServer { .. } => self
                .lsp_server_keys
                .iter()
                .position(|name| name == key)
                .map(ContentRow::LspServer),
            PageKind::Debugger => debugger::DEBUGGERS
                .iter()
                .position(|name| *name == key)
                .map(ContentRow::Debugger),
        }
    }

    /// The position of the first of `rows` listed, or the first row that
    /// can be selected.
    pub(super) fn cursor_on(&self, rows: impl IntoIterator<Item = ContentRow>) -> usize {
        let listed = self.content_rows();
        rows.into_iter()
            .find_map(|row| listed.iter().position(|r| *r == row))
            .unwrap_or_else(|| self.first_selectable_row())
    }

    /// Why the value typed last on the open page was refused, and the field
    /// it was typed in.
    pub(super) fn page_error(&self) -> Option<&(usize, String)> {
        self.shown_page()?.error.as_ref()
    }

    /// The shown page's buttons as drawn, and the one chosen.
    pub(super) fn page_buttons(&self) -> Option<([String; 2], usize)> {
        self.shown_page()
            .map(|page| (page.kind.buttons(), page.button))
    }

    /// Choose button `button` of the open page.
    pub(super) fn choose_page_button(&mut self, button: usize) {
        if let Some(page) = self.page.as_mut() {
            page.button = button;
        }
    }

    /// Choose the button to the left or right on the buttons row.
    pub(super) fn step_page_button(&mut self, forward: bool) {
        self.choose_page_button(if forward { DELETE } else { BACK });
    }

    /// Press the chosen button: back to the list, or the page's other
    /// button — delete what it has open, or reset a debugger.
    pub(super) fn press_page_button(&mut self) {
        let Some(page) = self.page.as_ref() else {
            return;
        };
        if page.button != DELETE {
            self.close_page();
            return;
        }
        let key = page.key.clone();
        match page.kind {
            PageKind::Connection { .. } => self.delete_connection(&key),
            PageKind::LspServer { .. } => self.delete_lsp_server(&key),
            PageKind::Debugger => self.reset_debugger(),
        }
    }

    /// The rows of the shown page.
    pub(super) fn page_rows(&self) -> Vec<ContentRow> {
        match self.shown_page().map(|page| page.kind) {
            Some(PageKind::Connection { .. }) => self.connection_page_rows(),
            Some(PageKind::LspServer { .. }) => self.lsp_server_page_rows(),
            Some(PageKind::Debugger) => self.debugger_page_rows(),
            None => Vec::new(),
        }
    }

    /// A field of the shown page, as its row shows it.
    pub(super) fn page_value(&self, index: usize) -> Option<String> {
        Some(match self.shown_page()?.kind {
            PageKind::Connection { .. } => self.connection_value(index),
            PageKind::LspServer { .. } => self.lsp_server_value(index),
            PageKind::Debugger => self.debugger_value(index),
        })
    }

    /// A field of the shown page as it is edited: the stored text, without
    /// the placeholder its row may show.
    pub(super) fn page_edit_text(&self, index: usize) -> Option<String> {
        Some(match self.shown_page()?.kind {
            PageKind::Connection { .. } => self.connection_edit_text(index),
            PageKind::LspServer { .. } => self.lsp_server_edit_text(index),
            PageKind::Debugger => self.debugger_edit_text(index),
        })
    }

    /// Store a text field typed on the shown page.
    pub(super) fn apply_page_text(&mut self, index: usize, text: &str) {
        match self.shown_page().map(|page| page.kind) {
            Some(PageKind::Connection { .. }) => self.apply_connection_text(index, text),
            Some(PageKind::LspServer { .. }) => self.apply_lsp_server_text(index, text),
            Some(PageKind::Debugger) => self.apply_debugger_text(index, text),
            None => {}
        }
    }
}
